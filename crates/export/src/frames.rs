//! Producing the frames of an export.

use clipforge_core::text::{TextId, paint_order};
use clipforge_core::timeline::frame_at;
use clipforge_core::{Project, Ticks};
#[cfg(test)]
use clipforge_render::Compositor;
use clipforge_render::{Frame, Frame16, FrameRenderer, RenderQuality, SourceProvider};

/// What the exporter gets for frame `i`.
#[derive(Debug)]
pub enum FrameRef {
    /// A newly rendered frame.
    New(Frame),
    /// A newly rendered 16-bit HLG frame (HDR export).
    Hdr(Frame16),
    /// The renderer could not produce the frame (HDR without a GPU).
    Unavailable,
    /// Pixel-identical to the previous frame (a still with no transition);
    /// the exporter re-sends the cached buffer without converting again.
    SameAsPrevious,
}

/// Anything that yields frames in order.
pub trait FrameSource {
    /// Total number of frames.
    fn len(&self) -> u64;

    fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Frame `index` in `0..len()`.
    fn frame(&mut self, index: u64) -> FrameRef;
}

/// What a still frame shows: the clip and the texts on it. Two frames with
/// the same key look the same.
type StillKey = (usize, Vec<TextId>);

/// Frames of a project timeline at full quality.
pub struct TimelineFrames<'a> {
    project: &'a Project,
    compositor: &'a dyn FrameRenderer,
    sources: &'a dyn SourceProvider,
    quality: RenderQuality,
    hdr: bool,
    frame_rate: clipforge_core::FrameRate,
    len: u64,
    /// What the last frame showed, if it was a still picture.
    last_key: Option<StillKey>,
}

impl std::fmt::Debug for TimelineFrames<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TimelineFrames")
            .field("len", &self.len)
            .finish()
    }
}

impl<'a> TimelineFrames<'a> {
    #[must_use]
    pub fn new(
        project: &'a Project,
        compositor: &'a dyn FrameRenderer,
        sources: &'a dyn SourceProvider,
        quality: RenderQuality,
    ) -> Self {
        let frame_rate = project.settings.frame_rate;
        TimelineFrames {
            project,
            compositor,
            sources,
            quality,
            hdr: false,
            frame_rate,
            len: frame_count(project, frame_rate),
            last_key: None,
        }
    }

    /// Exports at `frame_rate` instead of the project's (Advanced option).
    #[must_use]
    pub fn frame_rate(mut self, frame_rate: clipforge_core::FrameRate) -> Self {
        self.frame_rate = frame_rate;
        self.len = frame_count(self.project, frame_rate);
        self
    }

    /// Renders 16-bit HLG frames ([`FrameRef::Hdr`]) for an HDR export.
    #[must_use]
    pub fn hdr(mut self, hdr: bool) -> Self {
        self.hdr = hdr;
        self
    }

    fn time_of(&self, index: u64) -> Ticks {
        #[allow(clippy::cast_possible_wrap)]
        Ticks::from_frames(index as i64, self.frame_rate)
    }
}

/// Frames needed to cover the timeline, rounded up.
fn frame_count(project: &Project, frame_rate: clipforge_core::FrameRate) -> u64 {
    let total = clipforge_core::timeline::total_duration(&project.clips);
    let fd = frame_rate.frame_duration();
    #[allow(clippy::cast_sign_loss)]
    let len = ((total.flicks() + fd.flicks() - 1) / fd.flicks()).max(0) as u64;
    len
}

impl FrameSource for TimelineFrames<'_> {
    fn len(&self) -> u64 {
        self.len
    }

    fn frame(&mut self, index: u64) -> FrameRef {
        let t = self.time_of(index);
        // A still photo outside any transition shows the same picture for
        // every frame: key it by clip index and the texts on it so repeats
        // are free. Moving photos (Ken Burns), the opening transition and
        // texts coming in or going out change every frame.
        let key = frame_at(&self.project.clips, t).and_then(|at| {
            let (idx, local) = at.current;
            let clip = &self.project.clips[idx];
            // Playing in from black (first clip, or after a gap).
            let in_opening =
                local < clipforge_core::timeline::entry_overlap(&self.project.clips, idx);
            // Photos without movement and title cards look the same all through.
            let still = clip.is_still()
                && clip.motion == clipforge_core::Motion::None
                && !self.project.clip_moves(clip);
            if !still || at.outgoing.is_some() || in_opening {
                return None;
            }
            let texts = paint_order(&self.project.texts, t);
            texts
                .iter()
                .all(|text| text.is_still_at(t))
                .then(|| (idx, texts.iter().map(|text| text.id).collect()))
        });
        if key.is_some() && key == self.last_key {
            return FrameRef::SameAsPrevious;
        }
        self.last_key = key;
        if self.hdr {
            return self
                .compositor
                .render_hlg(self.project, t, self.quality, self.sources)
                .map_or(FrameRef::Unavailable, FrameRef::Hdr);
        }
        FrameRef::New(
            self.compositor
                .render(self.project, t, self.quality, self.sources),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use clipforge_core::project::{MediaRef, RefKind, Transition, TransitionKind};
    use clipforge_core::{Clip, Command, MediaId, Resolution};
    use clipforge_render::source::{MapProvider, SourceImage};

    fn project(secs: &[i64], dissolve: bool) -> (Project, MapProvider) {
        let mut p = Project::new();
        let mut provider = MapProvider::default();
        let mut entries = Vec::new();
        let mut media = Vec::new();
        for (i, s) in secs.iter().enumerate() {
            let id = MediaId::new();
            provider
                .images
                .insert(id, SourceImage::solid(16, 9, [i as u8 * 40, 0, 0]));
            media.push(MediaRef::new(id, RefKind::Photo, "/p"));
            let mut clip = Clip::photo(id, Ticks::from_seconds(*s));
            if dissolve && i > 0 {
                clip.transition_in = Transition {
                    kind: TransitionKind::CrossDissolve,
                    duration: Ticks::SECOND,
                };
            }
            entries.push((i, clip));
        }
        Command::InsertClips { entries, media }
            .apply(&mut p)
            .unwrap();
        (p, provider)
    }

    #[test]
    fn frame_count_rounds_up_and_repeats_stills() {
        let (p, provider) = project(&[2, 1], false);
        let c = Compositor::new();
        let mut frames =
            TimelineFrames::new(&p, &c, &provider, RenderQuality::Full(Resolution::FullHd));
        assert_eq!(frames.len(), 90);
        let mut new = 0;
        for i in 0..frames.len() {
            if matches!(frames.frame(i), FrameRef::New(_)) {
                new += 1;
            }
        }
        assert_eq!(new, 2, "one render per still");
    }

    #[test]
    fn texts_on_a_still_photo_all_show_up() {
        use clipforge_core::text::{TextAnimation, TextItem, TextMotion};
        let (mut p, provider) = project(&[10], false);
        let secs = Ticks::from_seconds;
        let cut = TextAnimation {
            kind: TextMotion::Cut,
            ..TextAnimation::default()
        };
        let mut first = TextItem::new("One", secs(1), secs(2));
        (first.enter, first.exit) = (cut, cut);
        // Fades in and out over half a second (the default).
        let second = TextItem::new("Two", secs(5), secs(2));
        Command::InsertTexts {
            entries: vec![(0, first), (1, second)],
        }
        .apply(&mut p)
        .unwrap();
        let c = Compositor::new();
        let mut frames = TimelineFrames::new(&p, &c, &provider, RenderQuality::Preview);
        // What the encoder gets: the last new frame, repeated.
        let mut shown: Option<Frame> = None;
        let mut new = 0;
        for i in 0..frames.len() {
            if let FrameRef::New(f) = frames.frame(i) {
                shown = Some(f);
                new += 1;
            }
            // Full renders are slow: compare a few frames around the texts.
            if [0, 29, 30, 60, 89, 90, 149, 157, 180, 202, 210, 299].contains(&i) {
                let t = Ticks::from_frames(i as i64, p.settings.frame_rate);
                let want = c.render(&p, t, RenderQuality::Preview, &provider);
                assert!(
                    shown.as_ref().is_some_and(|f| f.rgba == want.rgba),
                    "frame {i}"
                );
            }
        }
        assert!(new < 45, "still stretches are repeated, {new} rendered");
    }

    #[test]
    fn transitions_render_every_frame_in_the_overlap() {
        let (p, provider) = project(&[2, 2], true);
        let c = Compositor::new();
        let mut frames = TimelineFrames::new(&p, &c, &provider, RenderQuality::Preview);
        // total = 3 s -> 90 frames; overlap 1.0..2.0 s = 30 frames, plus 2 stills.
        assert_eq!(frames.len(), 90);
        let new = (0..frames.len())
            .filter(|i| matches!(frames.frame(*i), FrameRef::New(_)))
            .count();
        assert_eq!(new, 32);
    }

    #[test]
    fn photo_collages_repeat_and_video_collages_render_every_frame() {
        use clipforge_core::{Collage, CollageLayout, CollageSpacing};
        let (mut p, provider) = project(&[1, 1], false);
        let ids: Vec<MediaId> = p.clips.iter().map(|c| c.media).collect();
        let collage = Collage {
            layout: CollageLayout::TwoStacked,
            slots: ids.clone(),
            background: Default::default(),
            spacing: CollageSpacing::Thin,
            framing: Vec::new(),
        };
        p.clips = vec![Clip::collage(collage, Ticks::from_seconds(2))];
        let c = Compositor::new();
        let mut frames = TimelineFrames::new(&p, &c, &provider, RenderQuality::Preview);
        let new = (0..frames.len())
            .filter(|i| matches!(frames.frame(*i), FrameRef::New(_)))
            .count();
        assert_eq!(new, 1, "photos only: one picture for the whole collage");
        // The same collage with one of them as a video changes every frame.
        let v = p.media.get_mut(&ids[1]).unwrap();
        v.kind = RefKind::Video;
        v.duration = Some(Ticks::from_seconds(5));
        let mut frames = TimelineFrames::new(&p, &c, &provider, RenderQuality::Preview);
        let new = (0..frames.len())
            .filter(|i| matches!(frames.frame(*i), FrameRef::New(_)))
            .count();
        assert_eq!(new as u64, frames.len());
    }

    #[test]
    fn moving_photos_render_every_frame() {
        let (mut p, provider) = project(&[2], false);
        Command::SetMotion {
            indices: vec![0],
            motion: clipforge_core::Motion::ZoomIn,
        }
        .apply(&mut p)
        .unwrap();
        let c = Compositor::new();
        let mut frames = TimelineFrames::new(&p, &c, &provider, RenderQuality::Preview);
        let new = (0..frames.len())
            .filter(|i| matches!(frames.frame(*i), FrameRef::New(_)))
            .count();
        assert_eq!(new, 60, "2 s at 30 fps, all distinct");
    }

    #[test]
    fn transformed_photos_render_every_frame() {
        use clipforge_core::{Crop, Fit, Motion, Transform};
        let (mut p, mut provider) = project(&[1], false);
        let id = p.clips[0].media;
        provider
            .images
            .insert(id, SourceImage::solid(16, 9, [200, 100, 50]));
        let t = Transform {
            crop: Crop {
                left: 5_000,
                ..Crop::default()
            },
            ..Transform::IDENTITY
        };
        Command::SetFit {
            indices: vec![0],
            fit: Fit::Cover,
        }
        .apply(&mut p)
        .unwrap();
        Command::SetTransform {
            entries: vec![(0, t)],
        }
        .apply(&mut p)
        .unwrap();
        let c = Compositor::new();
        let probe = |f: &FrameRef| {
            let FrameRef::New(f) = f else {
                panic!("expected a new frame")
            };
            let at = |x: u32| {
                let i = ((f.height / 2 * f.width + x) * 4) as usize;
                f.rgba[i..i + 3].iter().map(|v| u32::from(*v)).sum::<u32>()
            };
            (at(1), at(f.width - 2))
        };
        // Still: the first frame is rendered, the cropped half is black.
        let mut frames = TimelineFrames::new(&p, &c, &provider, RenderQuality::Preview);
        let (left, right) = probe(&frames.frame(0));
        assert_eq!(left, 0, "the cropped half is black");
        assert!(right > 0, "the rest of the picture shows");
        // Moving: every frame is rendered, first and last keep the black.
        Command::SetMotion {
            indices: vec![0],
            motion: Motion::ZoomIn,
        }
        .apply(&mut p)
        .unwrap();
        let mut frames = TimelineFrames::new(&p, &c, &provider, RenderQuality::Preview);
        let n = frames.len();
        assert_eq!(n, 30);
        let mut new = 0;
        for i in 0..n {
            let f = frames.frame(i);
            if matches!(f, FrameRef::New(_)) {
                new += 1;
            }
            if i == 0 || i == n - 1 {
                assert_eq!(probe(&f).0, 0, "frame {i}: cropped half is black");
            }
        }
        assert_eq!(new, 30, "all distinct");
    }

    #[test]
    fn opening_transition_frames_are_rendered_individually() {
        let (mut p, provider) = project(&[2], false);
        let t = Transition {
            kind: TransitionKind::SlideLeft,
            duration: Ticks::SECOND,
        };
        Command::SetTransition {
            indices: vec![0],
            transition: t,
        }
        .apply(&mut p)
        .unwrap();
        let c = Compositor::new();
        let mut frames = TimelineFrames::new(&p, &c, &provider, RenderQuality::Preview);
        let new = (0..frames.len())
            .filter(|i| matches!(frames.frame(*i), FrameRef::New(_)))
            .count();
        assert_eq!(new, 31, "30 opening frames plus one still for the rest");
    }

    #[test]
    fn frame_rate_override_changes_the_count() {
        let (p, provider) = project(&[2, 1], false);
        let c = Compositor::new();
        let frames = TimelineFrames::new(&p, &c, &provider, RenderQuality::Preview)
            .frame_rate(clipforge_core::FrameRate::FPS_60);
        assert_eq!(frames.len(), 180);
    }

    #[test]
    fn hdr_frames_need_a_renderer_that_can_make_them() {
        // The CPU compositor has no HLG output.
        let (p, provider) = project(&[1], false);
        let c = Compositor::new();
        let mut frames = TimelineFrames::new(&p, &c, &provider, RenderQuality::Preview).hdr(true);
        assert!(matches!(frames.frame(0), FrameRef::Unavailable));
    }

    #[test]
    fn empty_project_has_no_frames() {
        let p = Project::new();
        let c = Compositor::new();
        let provider = MapProvider::default();
        let frames = TimelineFrames::new(&p, &c, &provider, RenderQuality::Preview);
        assert!(frames.is_empty());
    }
}
