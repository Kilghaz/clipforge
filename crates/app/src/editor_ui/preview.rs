//! Preview stills and the worker wiring (#24): decoded pictures come from
//! `PreviewStills` (decode jobs, never the UI thread); every rendered frame
//! carries the stills it missed, so the editor can keep the frame on screen
//! while a photo loads and render again once it is there.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use clipforge_core::{MediaId, Ticks};
use clipforge_jobs::Priority;
use clipforge_library::{ThumbLevel, ThumbRequest};
use clipforge_media::{Backends, MediaInfo, Prober};
use clipforge_render::{SourceImage, SourceProvider};

use super::{Inner, PREVIEW_IMAGE_BUDGET, lock};
use crate::editor_view;
use crate::player::Player;
use crate::preview_stills::{PreviewStills, StillState};

/// Preview pixels: stills from the library's 1280 px thumbnails (decoded by
/// jobs), video frames from the player's background fetchers. Shared with
/// the preview worker thread.
pub(super) struct PreviewSources {
    pub(super) stills: PreviewStills,
    missing: Mutex<HashSet<MediaId>>,
    pub(super) player: Arc<Player>,
    /// Path and probe info per video, for opening fetchers.
    videos: Mutex<HashMap<MediaId, (PathBuf, MediaInfo)>>,
    backends: Backends,
}

impl PreviewSources {
    pub(super) fn new(player: Arc<Player>, backends: Backends) -> PreviewSources {
        PreviewSources {
            stills: PreviewStills::new(PREVIEW_IMAGE_BUDGET),
            missing: Mutex::new(HashSet::new()),
            player,
            videos: Mutex::new(HashMap::new()),
            backends,
        }
    }

    /// Makes sure the player can open `media` (probes once).
    pub(super) fn register_video(&self, media: MediaId, path: &std::path::Path) {
        if lock(&self.videos).contains_key(&media) {
            return;
        }
        if let Ok(info) = self.backends.probe(path) {
            lock(&self.videos).insert(media, (path.to_path_buf(), info));
        }
    }

    /// Drops what is known about a video whose file moved: the next render
    /// probes and opens it at its new path.
    pub(super) fn forget_video(&self, media: MediaId) {
        lock(&self.videos).remove(&media);
        self.player.forget(media);
    }

    /// Ids the last render could not draw; cleared for the next render.
    pub(super) fn take_missing(&self) -> Vec<MediaId> {
        lock(&self.missing).drain().collect()
    }
}

impl SourceProvider for PreviewSources {
    fn still(&self, media: MediaId, _max_edge: u32) -> Option<SourceImage> {
        let hit = self.stills.get(media);
        if hit.is_none() {
            lock(&self.missing).insert(media);
        }
        hit
    }

    fn video_frame(
        &self,
        media: MediaId,
        source_time: Ticks,
        _max_edge: u32,
    ) -> Option<SourceImage> {
        self.player.video_frame(media, source_time, || {
            let videos = lock(&self.videos);
            let (path, info) = videos.get(&media)?;
            Some((path.clone(), info.clone()))
        })
    }
}

impl Inner {
    /// Asks the library for the preview thumbnail of every id that is not
    /// loaded yet and queues its decode. A thumbnail that is still being made
    /// is picked up by the thumbnail hook.
    pub(super) fn request_stills(&mut self, ids: &[MediaId], priority: Priority) {
        for &id in ids {
            if !matches!(self.preview.stills.state(id), StillState::Unknown) {
                continue;
            }
            match self
                .library
                .request_thumb_status(id, ThumbLevel::Preview, priority)
            {
                ThumbRequest::Ready(path) => {
                    self.preview
                        .stills
                        .load(&self.scheduler, id, path, priority);
                }
                ThumbRequest::Pending => {}
                ThumbRequest::Unavailable => {
                    self.preview.stills.mark_failed(id);
                    self.preview_dirty = true;
                }
            }
        }
    }

    /// Requests the photos of the clips next to the one at the playhead at
    /// a lower priority than the playhead's own, so stepping shows them at
    /// once.
    pub(super) fn prefetch_neighbours(&mut self) {
        let ids = editor_view::neighbour_media(&self.project, self.playhead);
        self.request_stills(&ids, Priority::Soon);
    }

    /// The library made (`Some`) or failed (`None`) the preview thumbnail.
    pub(super) fn preview_thumb(&mut self, id: MediaId, path: Option<PathBuf>) {
        if !self.project.clips.iter().any(|c| c.uses(id)) {
            return;
        }
        match path {
            Some(path) => {
                self.preview
                    .stills
                    .load(&self.scheduler, id, path, Priority::Interactive);
            }
            None => {
                self.preview.stills.mark_failed(id);
                self.preview_dirty = true;
            }
        }
    }

    /// Whether a frame that missed `missing` may replace the one on screen:
    /// the first frame always, later ones unless a photo is still loading
    /// (a photo that cannot load shows the placeholder).
    pub(super) fn show_rendered(&self, missing: &[MediaId]) -> bool {
        !self.preview_shown
            || missing
                .iter()
                .all(|&id| self.preview.stills.state(id) == StillState::Failed)
    }

    /// Stills decoded since the last tick: render again if a clip uses them.
    pub(super) fn pick_up_loaded_stills(&mut self) {
        for id in self.preview.stills.take_loaded() {
            if self.project.clips.iter().any(|c| c.uses(id)) {
                self.preview_dirty = true;
            }
        }
    }

    /// A project was opened or closed: forget the old project's pictures.
    pub(super) fn reset_preview(&mut self) {
        self.preview.stills.clear();
        self.preview_shown = false;
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::*;
    use crate::preview_worker::RenderedFrame;
    use crate::test_support::env;
    use crate::ui::EditorState;
    use slint::ComponentHandle;

    fn pixels(i: &super::super::Inner) -> Vec<u8> {
        let w = i.window.upgrade().unwrap();
        let img = w.global::<EditorState>().get_preview();
        img.to_rgba8()
            .map(|b| b.as_bytes().to_vec())
            .unwrap_or_default()
    }

    /// Requests the playhead frame and waits for the worker's answer.
    fn render(i: &mut Inner) -> RenderedFrame {
        i.render_preview();
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            if let Some(f) = i.worker.take_frame() {
                return f;
            }
            assert!(Instant::now() < deadline, "no frame");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// One tick that waits for the frame it asked for.
    fn tick_with_frame(i: &mut Inner) {
        i.preview_dirty = true;
        i.last_preview = Instant::now() - Duration::from_secs(1);
        i.tick();
        let deadline = Instant::now() + Duration::from_secs(20);
        while i.worker.peek_ready().is_none() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        i.tick();
    }

    fn preview_path(e: &crate::test_support::TestEnv, id: MediaId) -> PathBuf {
        let _ = e
            .library
            .request_thumb(id, ThumbLevel::Preview, Priority::Interactive);
        e.run_jobs();
        e.library
            .request_thumb(id, ThumbLevel::Preview, Priority::Interactive)
            .unwrap()
    }

    #[test]
    fn a_seek_to_an_undecoded_photo_renders_it_once_loaded() {
        let e = env();
        let ids = e.import(&["photo_landscape.jpg"], None);
        let c = e.editor();
        let mut i = c.inner.borrow_mut();
        i.add_media(&ids);
        let first = render(&mut i);
        assert_eq!(first.missing, vec![ids[0]]);
        i.request_stills(&first.missing, Priority::Interactive);
        e.run_jobs();
        let path = preview_path(&e, ids[0]);
        i.preview_thumb(ids[0], Some(path));
        e.run_jobs();
        i.pick_up_loaded_stills();
        assert!(i.preview_dirty, "the loaded photo asks for a render");
        let second = render(&mut i);
        assert!(second.missing.is_empty(), "no second seek needed");
    }

    #[test]
    fn the_shown_frame_stays_while_the_photo_loads() {
        let e = env();
        let ids = e.import(&["photo_landscape.jpg", "photo_portrait.png"], None);
        let c = e.editor();
        let mut i = c.inner.borrow_mut();
        i.add_media(&ids[..1]);
        // A's picture is loaded and shown.
        let path = preview_path(&e, ids[0]);
        i.preview_thumb(ids[0], Some(path));
        e.run_jobs();
        tick_with_frame(&mut i);
        assert!(i.preview_shown);
        let shown = pixels(&i);
        // B is not decoded yet: its frame (placeholder) is held back.
        i.add_media(&ids[1..]);
        i.playhead = total_start_of_second(&i);
        tick_with_frame(&mut i);
        assert_eq!(pixels(&i), shown, "the frame on screen is kept");
        // Once B is loaded its frame shows.
        let path = preview_path(&e, ids[1]);
        i.preview_thumb(ids[1], Some(path));
        e.run_jobs();
        i.pick_up_loaded_stills();
        tick_with_frame(&mut i);
        assert_ne!(pixels(&i), shown, "B's frame shows");
    }

    fn total_start_of_second(i: &Inner) -> Ticks {
        clipforge_core::timeline::total_duration(&i.project.clips[..1])
    }

    #[test]
    fn a_photo_that_cannot_load_shows_the_placeholder() {
        let e = env();
        let ids = e.import(&["photo_landscape.jpg", "photo_portrait.png"], None);
        let c = e.editor();
        let mut i = c.inner.borrow_mut();
        i.add_media(&ids[..1]);
        let path = preview_path(&e, ids[0]);
        i.preview_thumb(ids[0], Some(path));
        e.run_jobs();
        tick_with_frame(&mut i);
        let shown = pixels(&i);
        i.add_media(&ids[1..]);
        i.playhead = total_start_of_second(&i);
        i.preview_thumb(ids[1], None);
        assert_eq!(i.preview.stills.state(ids[1]), StillState::Failed);
        assert!(i.preview_dirty);
        tick_with_frame(&mut i);
        assert_ne!(pixels(&i), shown, "the placeholder frame replaced it");
    }

    #[test]
    fn preview_pictures_are_decoded_by_jobs() {
        let e = env();
        let ids = e.import(&["photo_landscape.jpg"], None);
        let c = e.editor();
        let mut i = c.inner.borrow_mut();
        i.add_media(&ids);
        let path = preview_path(&e, ids[0]);
        assert_eq!(e.scheduler.queued(), 0);
        i.preview_thumb(ids[0], Some(path));
        assert!(e.scheduler.queued() > 0, "queued, not decoded inline");
        assert_eq!(i.preview.stills.state(ids[0]), StillState::Loading);
        e.run_jobs();
        assert_eq!(i.preview.stills.state(ids[0]), StillState::Ready);
    }

    #[test]
    fn the_thumb_hook_with_none_marks_the_photo_failed() {
        let e = env();
        let ids = e.import(&["photo_landscape.jpg"], None);
        let c = e.editor();
        let mut i = c.inner.borrow_mut();
        i.add_media(&ids);
        i.preview_dirty = false;
        i.preview_thumb(ids[0], None);
        assert_eq!(i.preview.stills.state(ids[0]), StillState::Failed);
        assert!(i.preview_dirty);
    }

    #[test]
    fn a_seek_requests_the_neighbours_at_a_lower_priority() {
        let e = env();
        let ids = e.import(
            &[
                "photo_landscape.jpg",
                "photo_portrait.png",
                "photo_square.tif",
            ],
            None,
        );
        let c = e.editor();
        let mut i = c.inner.borrow_mut();
        i.add_media(&ids);
        let paths: Vec<PathBuf> = ids.iter().map(|&id| preview_path(&e, id)).collect();
        assert!(paths.len() == 3);
        let mid = clipforge_core::timeline::placements(&i.project.clips)[1].start;
        i.playhead = mid;
        let cur = i.project.clips[1].media;
        i.request_stills(&[cur], Priority::Interactive);
        i.render_preview();
        for n in [i.project.clips[0].media, i.project.clips[2].media] {
            assert_eq!(i.preview.stills.state(n), StillState::Loading, "{n:?}");
        }
        assert_eq!(e.scheduler.queued(), 3);
        assert!(e.scheduler.run_one());
        assert_eq!(i.preview.stills.state(cur), StillState::Ready);
    }
}
