//! Sharpness of the part of each photo the video shows (#30), for the
//! timeline cards. Scoring decodes pictures, so it runs as background jobs
//! (cancellable, off the UI thread); the scores are cached per visible part
//! and any framing change makes a new key that is scored again.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use clipforge_core::{ClipId, MediaId, Project, Quarter};
use clipforge_jobs::{JobHandle, Priority};
use clipforge_media::sharpness::{ANALYSIS_EDGE, penalised, score_region};
use clipforge_media::{Backends, Rotation, StillDecoder};
use crossbeam_channel::{Receiver, Sender};
use tracing::debug;

use super::Inner;
use crate::editor_view::sharpness::{VisiblePart, visible_parts};

/// What a score depends on: the picture, how it is turned, the part of it
/// that shows (in thousandths) and the size it shows at.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct PartKey {
    media: MediaId,
    turn: Quarter,
    src_milli: (i32, i32, i32, i32),
    out: (u32, u32),
}

impl PartKey {
    fn of(part: &VisiblePart) -> PartKey {
        #[allow(clippy::cast_possible_truncation)]
        let milli = |v: f64| (v * 1000.0).round() as i32;
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let px = |v: f64| v.round().max(1.0) as u32;
        PartKey {
            media: part.media,
            turn: part.turn,
            src_milli: (
                milli(part.src.x),
                milli(part.src.y),
                milli(part.src.width),
                milli(part.src.height),
            ),
            out: (px(part.out_px.0), px(part.out_px.1)),
        }
    }
}

/// The cache of scores and the jobs filling it.
pub(super) struct Sharpness {
    scores: HashMap<PartKey, u8>,
    /// Decode failed: not tried again until the picture changes.
    failed: HashSet<PartKey>,
    inflight: HashMap<PartKey, JobHandle>,
    /// The picture file each media was scored from, to drop its scores when
    /// the file changes (a cleaned copy appears or goes).
    pictures: HashMap<MediaId, PathBuf>,
    tx: Sender<(PartKey, Option<u8>)>,
    rx: Receiver<(PartKey, Option<u8>)>,
}

impl Sharpness {
    pub(super) fn new() -> Sharpness {
        let (tx, rx) = crossbeam_channel::unbounded();
        Sharpness {
            scores: HashMap::new(),
            failed: HashSet::new(),
            inflight: HashMap::new(),
            pictures: HashMap::new(),
            tx,
            rx,
        }
    }

    fn forget(&mut self, media: MediaId) {
        self.scores.retain(|k, _| k.media != media);
        self.failed.retain(|k| k.media != media);
    }
}

impl Drop for Sharpness {
    fn drop(&mut self) {
        for h in self.inflight.values() {
            h.cancel();
        }
    }
}

impl Inner {
    /// Known score of a clip (the worst cell for a collage); `None` while
    /// any part is unscored or the clip shows no photo.
    pub(super) fn clip_sharpness(&self, clip: ClipId) -> Option<u8> {
        let c = self.project.clips.iter().find(|c| c.id == clip)?;
        let parts = visible_parts(&self.project, c, self.project.reference_frame());
        if parts.is_empty() {
            return None;
        }
        parts
            .iter()
            .map(|p| self.sharp.scores.get(&PartKey::of(p)).copied())
            .collect::<Option<Vec<u8>>>()?
            .into_iter()
            .min()
    }

    /// Queues scoring jobs for the parts without a cached score; returns how
    /// many scores are still pending.
    pub(super) fn score_timeline(&mut self, out: (u32, u32), priority: Priority) -> usize {
        self.forget_changed_pictures();
        let mut wanted: Vec<(PartKey, VisiblePart)> = Vec::new();
        for clip in &self.project.clips {
            for part in visible_parts(&self.project, clip, out) {
                let key = PartKey::of(&part);
                let known = self.sharp.scores.contains_key(&key)
                    || self.sharp.failed.contains(&key)
                    || self.sharp.inflight.contains_key(&key)
                    || wanted.iter().any(|(k, _)| *k == key);
                if !known {
                    wanted.push((key, part));
                }
            }
        }
        for (key, part) in wanted {
            let Some(r) = self.project.media.get(&part.media) else {
                continue;
            };
            let Some(native) = r.pixel_size.filter(|&(w, h)| w > 0 && h > 0) else {
                continue;
            };
            let picture = r.picture_path().to_path_buf();
            let original = r.path.clone();
            let backends = self.backends.clone();
            let tx = self.sharp.tx.clone();
            let handle = self
                .scheduler
                .submit(priority, "timeline-sharpness", move |ctx| {
                    ctx.token.check()?;
                    let score = score_part(&backends, &picture, &original, native, &part, || {
                        ctx.token.is_cancelled()
                    });
                    let _ = tx.send((key, score));
                    Ok(())
                });
            self.sharp.inflight.insert(key, handle);
        }
        self.sharp.inflight.len()
    }

    /// Takes the scores jobs have finished; true when any arrived (the
    /// timeline needs a refresh).
    pub(super) fn pick_up_sharpness(&mut self) -> bool {
        let mut any = false;
        while let Ok((key, score)) = self.sharp.rx.try_recv() {
            self.sharp.inflight.remove(&key);
            match score {
                Some(s) => {
                    self.sharp.scores.insert(key, s);
                }
                None => {
                    self.sharp.failed.insert(key);
                }
            }
            any = true;
        }
        any
    }

    /// Drops the scores of a picture whose file changed.
    fn forget_changed_pictures(&mut self) {
        let now: HashMap<MediaId, PathBuf> = media_pictures(&self.project);
        let changed: Vec<MediaId> = now
            .iter()
            .filter(|(id, p)| self.sharp.pictures.get(id).is_some_and(|old| old != *p))
            .map(|(id, _)| *id)
            .collect();
        for id in changed {
            self.sharp.forget(id);
        }
        self.sharp.pictures = now;
    }
}

fn media_pictures(project: &Project) -> HashMap<MediaId, PathBuf> {
    project
        .media
        .iter()
        .map(|(id, r)| (*id, r.picture_path().to_path_buf()))
        .collect()
}

/// A quarter turn as the media crate's rotation.
fn rotation_of(q: Quarter) -> Rotation {
    match q {
        Quarter::None => Rotation::None,
        Quarter::Cw90 => Rotation::Cw90,
        Quarter::Cw180 => Rotation::Cw180,
        Quarter::Cw270 => Rotation::Cw270,
    }
}

/// Decodes the picture just large enough for the visible part to be about
/// `ANALYSIS_EDGE` long, scores that part and takes off the enlargement
/// penalty. `None` when the picture cannot be read.
fn score_part(
    backends: &Backends,
    picture: &Path,
    original: &Path,
    native: (u32, u32),
    part: &VisiblePart,
    cancelled: impl Fn() -> bool,
) -> Option<u8> {
    let (nw, nh) = if part.turn.swaps_dimensions() {
        (f64::from(native.1), f64::from(native.0))
    } else {
        (f64::from(native.0), f64::from(native.1))
    };
    let share = part.src.width.max(part.src.height).max(1e-3);
    let wanted = (f64::from(ANALYSIS_EDGE) / share).ceil();
    let long = nw.max(nh);
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let edge = wanted.min(long) as u32;
    let path = if picture.is_file() { picture } else { original };
    let img = match backends.decode_scaled(path, edge.max(1)) {
        Ok(img) => img,
        Err(e) => {
            debug!(path = %path.display(), error = %e, "timeline sharpness: decode failed");
            return None;
        }
    };
    if cancelled() {
        return None;
    }
    let img = img.rotated(rotation_of(part.turn));
    let (iw, ih) = (f64::from(img.width), f64::from(img.height));
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let region = {
        let x = (part.src.x * iw).floor().clamp(0.0, iw - 1.0);
        let y = (part.src.y * ih).floor().clamp(0.0, ih - 1.0);
        let w = (part.src.width * iw).round().clamp(1.0, iw - x);
        let h = (part.src.height * ih).round().clamp(1.0, ih - y);
        (x as u32, y as u32, w as u32, h as u32)
    };
    let score = score_region(&img.rgba, img.width, img.height, region);
    let enlargement =
        (part.out_px.0 / (part.src.width * nw)).max(part.out_px.1 / (part.src.height * nh));
    Some(penalised(score, enlargement))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::env;
    use clipforge_media::sharpness::Level;

    fn scored(i: &mut Inner) {
        i.pick_up_sharpness();
    }

    #[test]
    fn a_small_photo_blown_up_to_the_frame_is_too_blurry() {
        let e = env();
        let ids = e.import(&["photo_landscape.jpg"], None);
        let c = e.editor();
        let mut i = c.inner.borrow_mut();
        i.add_media(&ids);
        let clip = i.project.clips[0].id;
        assert_eq!(i.clip_sharpness(clip), None, "nothing scored yet");
        let out = i.project.reference_frame();
        i.score_timeline(out, Priority::Background);
        assert_eq!(i.clip_sharpness(clip), None, "still queued");
        e.run_jobs();
        scored(&mut i);
        let s = i.clip_sharpness(clip).expect("scored");
        assert_eq!(Level::of(s), Level::TooBlurry, "320 px shown at 1080p: {s}");
    }

    #[test]
    fn a_framing_change_scores_the_new_part() {
        let e = env();
        let ids = e.import(&["photo_landscape.jpg"], None);
        let c = e.editor();
        let mut i = c.inner.borrow_mut();
        i.add_media(&ids);
        let out = i.project.reference_frame();
        e.run_jobs();
        scored(&mut i);
        let before = i.sharp.scores.len();
        assert!(before >= 1);
        // Zoom in: another part of the picture shows.
        i.project.clips[0].transform.zoom = 20_000;
        let clip = i.project.clips[0].id;
        assert_eq!(i.clip_sharpness(clip), None, "a new key is unscored");
        assert_eq!(i.score_timeline(out, Priority::Background), 1);
        e.run_jobs();
        scored(&mut i);
        assert!(i.clip_sharpness(clip).is_some());
        assert_eq!(
            i.sharp.scores.len(),
            before + 1,
            "the old score stays cached"
        );
    }

    #[test]
    fn a_collage_card_shows_its_worst_cell() {
        let e = env();
        let ids = e.import(&["photo_landscape.jpg", "photo_portrait.png"], None);
        let c = e.editor();
        let mut i = c.inner.borrow_mut();
        i.add_media(&ids);
        let collage = clipforge_core::Collage {
            layout: clipforge_core::CollageLayout::TwoSideBySide,
            slots: ids.clone(),
            background: clipforge_core::project::TitleBackground::Black,
            spacing: clipforge_core::CollageSpacing::default(),
            framing: Vec::new(),
        };
        let clip = clipforge_core::Clip::collage(collage, clipforge_core::Ticks::from_seconds(3));
        let id = clip.id;
        i.project.clips.push(clip);
        let out = i.project.reference_frame();
        i.score_timeline(out, Priority::Background);
        e.run_jobs();
        scored(&mut i);
        let parts = visible_parts(&i.project, &i.project.clips[2], out);
        assert_eq!(parts.len(), 2);
        let worst = parts
            .iter()
            .filter_map(|p| i.sharp.scores.get(&PartKey::of(p)).copied())
            .min();
        assert!(worst.is_some());
        assert_eq!(i.clip_sharpness(id), worst);
    }

    #[test]
    fn a_cached_score_is_not_scored_again() {
        let e = env();
        let ids = e.import(&["photo_landscape.jpg"], None);
        let c = e.editor();
        let mut i = c.inner.borrow_mut();
        i.add_media(&ids);
        e.run_jobs();
        scored(&mut i);
        let out = i.project.reference_frame();
        assert_eq!(i.score_timeline(out, Priority::Background), 0);
        assert!(!e.scheduler.run_one(), "no job was queued");
    }

    #[test]
    fn jobs_in_flight_are_not_queued_twice() {
        let e = env();
        let ids = e.import(&["photo_landscape.jpg"], None);
        let c = e.editor();
        let mut i = c.inner.borrow_mut();
        i.add_media(&ids);
        let out = i.project.reference_frame();
        assert_eq!(i.score_timeline(out, Priority::Background), 1);
        assert_eq!(i.score_timeline(out, Priority::Background), 1);
        assert!(e.scheduler.run_one());
        assert!(!e.scheduler.run_one(), "a single job");
    }
}
