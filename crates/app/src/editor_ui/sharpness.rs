//! Sharpness of the part of each photo the video shows (#30), for the
//! timeline cards. Scoring decodes pictures, so it runs as background jobs
//! (cancellable, off the UI thread); the scores are cached per visible part
//! and any framing change makes a new key that is scored again.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use clipforge_core::{Clip, ClipId, MediaId, Project, Quarter};
use clipforge_jobs::{JobHandle, Priority};
use clipforge_media::sharpness::{ANALYSIS_EDGE, penalised, score_region};
use clipforge_media::{Backends, Rotation, StillDecoder};
use crossbeam_channel::{Receiver, Sender};
use tracing::debug;

use super::Inner;
use crate::editor_view::sharpness::{VisiblePart, visible_parts};

/// What a score depends on: the picture file, how it is turned, the part of
/// it that shows and the size it shows at. `src` is rounded to thousandths
/// and `out` to whole pixels, so tiny changes keep the cached score. The
/// picture is a hash of `MediaRef::picture_path()`: a cleaned copy appearing
/// or going gives new keys, and a late result of an old job lands under a
/// dead key.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct PartKey {
    media: MediaId,
    picture: u64,
    turn: Quarter,
    src_milli: (i32, i32, i32, i32),
    out: (u32, u32),
}

impl PartKey {
    fn of(project: &Project, part: &VisiblePart) -> PartKey {
        use std::hash::{Hash, Hasher};
        #[allow(clippy::cast_possible_truncation)]
        let milli = |v: f64| (v * 1000.0).round() as i32;
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let px = |v: f64| v.round().max(1.0) as u32;
        let mut h = std::collections::hash_map::DefaultHasher::new();
        if let Some(r) = project.media.get(&part.media) {
            r.picture_path().hash(&mut h);
        }
        PartKey {
            media: part.media,
            picture: h.finish(),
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

/// What the timeline knows about a clip's sharpness.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ClipSharpness {
    /// Not a photo or a collage: nothing to judge.
    NotApplicable,
    /// At least one part is queued or running.
    Pending,
    /// Cannot be scored: a decode failed, or a photo has no `pixel_size`
    /// (it then shows no part at all). Final until the picture changes.
    Failed,
    /// The score (the worst part for a collage; photo cells without a
    /// `pixel_size` are ignored).
    Score(u8),
}

enum Outcome {
    Score(u8),
    Failed,
    /// The job never produced a result (cancelled, dropped, panicked).
    Cancelled,
}

struct Message {
    key: PartKey,
    serial: u64,
    outcome: Outcome,
}

/// Sends `Cancelled` when dropped without a result, so a key never stays
/// pending (cancelled while queued, before start, or a panic).
struct Guard {
    tx: Sender<Message>,
    key: PartKey,
    serial: u64,
    sent: bool,
}

impl Guard {
    fn send(mut self, outcome: Outcome) {
        self.sent = true;
        let _ = self.tx.send(Message {
            key: self.key,
            serial: self.serial,
            outcome,
        });
    }
}

impl Drop for Guard {
    fn drop(&mut self) {
        if !self.sent {
            let _ = self.tx.send(Message {
                key: self.key,
                serial: self.serial,
                outcome: Outcome::Cancelled,
            });
        }
    }
}

struct Pending {
    handle: JobHandle,
    serial: u64,
    priority: Priority,
}

/// The cache of scores and the jobs filling it.
pub(super) struct Sharpness {
    scores: HashMap<PartKey, u8>,
    /// Decode failed: not tried again (the key changes with the picture).
    failed: HashSet<PartKey>,
    inflight: HashMap<PartKey, Pending>,
    next_serial: u64,
    tx: Sender<Message>,
    rx: Receiver<Message>,
}

impl Sharpness {
    pub(super) fn new() -> Sharpness {
        let (tx, rx) = crossbeam_channel::unbounded();
        Sharpness {
            scores: HashMap::new(),
            failed: HashSet::new(),
            inflight: HashMap::new(),
            next_serial: 0,
            tx,
            rx,
        }
    }
}

impl Drop for Sharpness {
    fn drop(&mut self) {
        for p in self.inflight.values() {
            p.handle.cancel();
        }
    }
}

impl Inner {
    /// The sharpness of a clip at output size `out`. `out` must be the size
    /// `score_timeline` is given (ST-24: `project.reference_frame()` after
    /// it set `export_resolution`).
    #[allow(dead_code)] // ST-24 (export warning) and the tests
    pub(super) fn clip_sharpness(&self, clip: ClipId, out: (u32, u32)) -> ClipSharpness {
        match self.project.clips.iter().find(|c| c.id == clip) {
            Some(c) => self.clip_state(c, out),
            None => ClipSharpness::NotApplicable,
        }
    }

    /// `clip_sharpness` for a clip at hand (no search; for per-row use).
    pub(super) fn clip_state(&self, clip: &Clip, out: (u32, u32)) -> ClipSharpness {
        let parts = visible_parts(&self.project, clip, out);
        if parts.is_empty() {
            return if clip.is_photo() {
                ClipSharpness::Failed
            } else {
                ClipSharpness::NotApplicable
            };
        }
        let mut worst: Option<u8> = None;
        let mut pending = false;
        for p in &parts {
            let key = PartKey::of(&self.project, p);
            if let Some(&s) = self.sharp.scores.get(&key) {
                worst = Some(worst.map_or(s, |w| w.min(s)));
            } else if self.sharp.failed.contains(&key) {
                return ClipSharpness::Failed;
            } else {
                pending = true;
            }
        }
        match (pending, worst) {
            (false, Some(s)) => ClipSharpness::Score(s),
            _ => ClipSharpness::Pending,
        }
    }

    /// The parts the current timeline needs at `out`, once each.
    fn wanted_parts(&self, out: (u32, u32)) -> HashMap<PartKey, VisiblePart> {
        let mut wanted = HashMap::new();
        for clip in &self.project.clips {
            for part in visible_parts(&self.project, clip, out) {
                wanted
                    .entry(PartKey::of(&self.project, &part))
                    .or_insert(part);
            }
        }
        wanted
    }

    /// How many scores the current timeline at `out` still waits for
    /// (stale keys of earlier framings do not count).
    #[allow(dead_code)] // ST-24 (export warning) and the tests
    pub(super) fn sharpness_pending(&self, out: (u32, u32)) -> usize {
        self.wanted_parts(out)
            .keys()
            .filter(|k| self.sharp.inflight.contains_key(k))
            .count()
    }

    /// Queues scoring jobs for the parts without a cached score at
    /// `priority`, raises the priority of queued ones, and cancels jobs the
    /// timeline no longer needs. Returns `sharpness_pending(out)`.
    pub(super) fn score_timeline(&mut self, out: (u32, u32), priority: Priority) -> usize {
        let wanted = self.wanted_parts(out);
        let unwanted: Vec<PartKey> = self
            .sharp
            .inflight
            .keys()
            .filter(|k| !wanted.contains_key(k))
            .copied()
            .collect();
        for key in unwanted {
            if let Some(p) = self.sharp.inflight.remove(&key) {
                p.handle.cancel();
                self.scheduler.cancel(p.handle.id);
            }
        }
        let mut pending = 0;
        for (key, part) in wanted {
            if self.sharp.scores.contains_key(&key) || self.sharp.failed.contains(&key) {
                continue;
            }
            if let Some(p) = self.sharp.inflight.get_mut(&key) {
                pending += 1;
                if priority < p.priority && self.scheduler.reprioritize(p.handle.id, priority) {
                    p.priority = priority;
                }
                continue;
            }
            let Some(r) = self.project.media.get(&part.media) else {
                continue;
            };
            let Some(native) = r.pixel_size.filter(|&(w, h)| w > 0 && h > 0) else {
                continue;
            };
            pending += 1;
            let picture = r.picture_path().to_path_buf();
            let original = r.path.clone();
            let backends = self.backends.clone();
            self.sharp.next_serial += 1;
            let serial = self.sharp.next_serial;
            let guard = Guard {
                tx: self.sharp.tx.clone(),
                key,
                serial,
                sent: false,
            };
            let handle = self
                .scheduler
                .submit(priority, "timeline-sharpness", move |ctx| {
                    ctx.token.check()?;
                    let scored = score_part(&backends, &picture, &original, native, &part, || {
                        ctx.token.is_cancelled()
                    });
                    guard.send(match scored {
                        Scored::Score(s) => Outcome::Score(s),
                        Scored::Failed => Outcome::Failed,
                        Scored::Cancelled => Outcome::Cancelled,
                    });
                    Ok(())
                });
            self.sharp.inflight.insert(
                key,
                Pending {
                    handle,
                    serial,
                    priority,
                },
            );
        }
        pending
    }

    /// Takes the results jobs have finished; true when the timeline needs a
    /// refresh.
    pub(super) fn pick_up_sharpness(&mut self) -> bool {
        let mut any = false;
        while let Ok(m) = self.sharp.rx.try_recv() {
            let current = self
                .sharp
                .inflight
                .get(&m.key)
                .is_some_and(|p| p.serial == m.serial);
            if current {
                self.sharp.inflight.remove(&m.key);
            }
            match m.outcome {
                // A finished score is valid for its key even from an old job.
                Outcome::Score(s) => {
                    self.sharp.scores.insert(m.key, s);
                    any = true;
                }
                Outcome::Failed => {
                    self.sharp.failed.insert(m.key);
                    any = true;
                }
                Outcome::Cancelled => any |= current,
            }
        }
        any
    }
}

enum Scored {
    Score(u8),
    Failed,
    Cancelled,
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
/// penalty.
fn score_part(
    backends: &Backends,
    picture: &Path,
    original: &Path,
    native: (u32, u32),
    part: &VisiblePart,
    cancelled: impl Fn() -> bool,
) -> Scored {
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
            return Scored::Failed;
        }
    };
    if cancelled() {
        return Scored::Cancelled;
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
    Scored::Score(penalised(score, enlargement))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;
    use crate::test_support::env;
    use clipforge_core::project::TitleBackground;
    use clipforge_core::{Collage, CollageLayout, CollageSpacing, Ticks};
    use clipforge_media::sharpness::Level;
    use slint::Model;

    fn level(s: ClipSharpness) -> Level {
        match s {
            ClipSharpness::Score(s) => Level::of(s),
            other => panic!("not scored: {other:?}"),
        }
    }

    #[test]
    fn a_small_photo_blown_up_to_the_frame_is_too_blurry() {
        let e = env();
        let ids = e.import(&["photo_landscape.jpg"], None);
        let c = e.editor();
        let mut i = c.inner.borrow_mut();
        i.add_media(&ids);
        let clip = i.project.clips[0].id;
        let out = i.project.reference_frame();
        assert_eq!(i.clip_sharpness(clip, out), ClipSharpness::Pending);
        assert_eq!(i.sharpness_pending(out), 1);
        e.run_jobs();
        i.pick_up_sharpness();
        assert_eq!(i.sharpness_pending(out), 0);
        assert_eq!(level(i.clip_sharpness(clip, out)), Level::TooBlurry);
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
        i.pick_up_sharpness();
        let before = i.sharp.scores.len();
        // A crop area, then a zoom: each is another part of the picture.
        let id = ids[0];
        if let Some(m) = i.project.media.get_mut(&id) {
            m.crop = Some(clipforge_core::CropArea {
                x: 1000,
                y: 1000,
                width: 6000,
                height: 6000,
            });
        }
        let clip = i.project.clips[0].id;
        assert_eq!(i.clip_sharpness(clip, out), ClipSharpness::Pending);
        assert_eq!(i.score_timeline(out, Priority::Background), 1);
        e.run_jobs();
        i.pick_up_sharpness();
        assert!(matches!(
            i.clip_sharpness(clip, out),
            ClipSharpness::Score(_)
        ));
        assert_eq!(
            i.sharp.scores.len(),
            before + 1,
            "the old score stays cached"
        );
        i.project.clips[0].transform.zoom = 20_000;
        assert_eq!(i.score_timeline(out, Priority::Background), 1);
        assert_eq!(i.sharpness_pending(out), 1);
    }

    #[test]
    fn a_collage_card_shows_its_worst_cell() {
        let e = env();
        let ids = e.import(&["photo_landscape.jpg", "photo_portrait.png"], None);
        let c = e.editor();
        let mut i = c.inner.borrow_mut();
        i.add_media(&ids);
        let collage = Collage {
            layout: CollageLayout::TwoSideBySide,
            slots: ids.clone(),
            background: TitleBackground::Black,
            spacing: CollageSpacing::default(),
            framing: Vec::new(),
        };
        let clip = Clip::collage(collage, Ticks::from_seconds(3));
        let id = clip.id;
        i.project.clips.push(clip);
        let out = i.project.reference_frame();
        i.score_timeline(out, Priority::Background);
        e.run_jobs();
        i.pick_up_sharpness();
        let parts = visible_parts(&i.project, &i.project.clips[2], out);
        assert_eq!(parts.len(), 2);
        let worst = parts
            .iter()
            .filter_map(|p| i.sharp.scores.get(&PartKey::of(&i.project, p)).copied())
            .min()
            .expect("scored");
        assert_eq!(i.clip_sharpness(id, out), ClipSharpness::Score(worst));
    }

    #[test]
    fn a_cached_score_is_not_scored_again() {
        let e = env();
        let ids = e.import(&["photo_landscape.jpg"], None);
        let c = e.editor();
        let mut i = c.inner.borrow_mut();
        i.add_media(&ids);
        e.run_jobs();
        i.pick_up_sharpness();
        let out = i.project.reference_frame();
        assert_eq!(i.score_timeline(out, Priority::Background), 0);
        assert!(!e.scheduler.run_one(), "no job was queued");
    }

    #[test]
    fn jobs_in_flight_are_not_queued_twice_and_get_a_higher_priority() {
        let e = env();
        let ids = e.import(&["photo_landscape.jpg"], None);
        let c = e.editor();
        let mut i = c.inner.borrow_mut();
        i.add_media(&ids);
        let out = i.project.reference_frame();
        assert_eq!(i.score_timeline(out, Priority::Background), 1);
        assert!(
            i.sharp
                .inflight
                .values()
                .all(|p| p.priority == Priority::Background)
        );
        assert_eq!(i.score_timeline(out, Priority::Interactive), 1);
        assert!(
            i.sharp
                .inflight
                .values()
                .all(|p| p.priority == Priority::Interactive),
            "the queued job was raised"
        );
        assert!(e.scheduler.run_one());
        assert!(!e.scheduler.run_one(), "a single job");
    }

    #[test]
    fn a_decode_failure_is_final_and_not_pending() {
        let e = env();
        let ids = e.import(&["photo_landscape.jpg"], None);
        let c = e.editor();
        let mut i = c.inner.borrow_mut();
        i.add_media(&ids);
        let out = i.project.reference_frame();
        if let Some(m) = i.project.media.get(&ids[0]) {
            std::fs::remove_file(&m.path).unwrap();
        }
        e.run_jobs();
        i.pick_up_sharpness();
        let clip = i.project.clips[0].id;
        assert_eq!(i.sharpness_pending(out), 0);
        assert_eq!(i.clip_sharpness(clip, out), ClipSharpness::Failed);
        assert_eq!(
            i.score_timeline(out, Priority::Background),
            0,
            "not retried"
        );
    }

    #[test]
    fn a_cancelled_queued_job_is_no_longer_pending() {
        let e = env();
        let ids = e.import(&["photo_landscape.jpg"], None);
        let c = e.editor();
        let mut i = c.inner.borrow_mut();
        i.add_media(&ids);
        let out = i.project.reference_frame();
        e.scheduler.cancel_all_queued();
        assert!(i.pick_up_sharpness());
        assert_eq!(i.sharp.inflight.len(), 0);
        assert_eq!(i.sharpness_pending(out), 0);
        // The next sync queues it again.
        assert_eq!(i.score_timeline(out, Priority::Background), 1);
    }

    #[test]
    fn a_cleaned_copy_appearing_rescores_and_a_late_old_result_is_not_used() {
        let e = env();
        let ids = e.import(&["photo_landscape.jpg"], None);
        let c = e.editor();
        let mut i = c.inner.borrow_mut();
        i.add_media(&ids);
        let out = i.project.reference_frame();
        let clip = i.project.clips[0].id;
        // The job for the original is queued; now a cleaned copy appears.
        let cleaned = i.project.media[&ids[0]].path.with_file_name("cleaned.jpg");
        std::fs::copy(&i.project.media[&ids[0]].path, &cleaned).unwrap();
        if let Some(m) = i.project.media.get_mut(&ids[0]) {
            m.cleaned = Some(cleaned);
        }
        assert_eq!(i.clip_sharpness(clip, out), ClipSharpness::Pending);
        // The old job is cancelled as unwanted, a new one queued.
        assert_eq!(i.score_timeline(out, Priority::Background), 1);
        e.run_jobs();
        i.pick_up_sharpness();
        assert!(matches!(
            i.clip_sharpness(clip, out),
            ClipSharpness::Score(_)
        ));
        assert_eq!(i.sharpness_pending(out), 0);
    }

    #[test]
    fn a_photo_without_a_size_cannot_be_scored() {
        let e = env();
        let ids = e.import(&["photo_landscape.jpg"], None);
        let c = e.editor();
        let mut i = c.inner.borrow_mut();
        i.add_media(&ids);
        if let Some(m) = i.project.media.get_mut(&ids[0]) {
            m.pixel_size = None;
        }
        let out = i.project.reference_frame();
        let clip = i.project.clips[0].id;
        assert_eq!(i.clip_sharpness(clip, out), ClipSharpness::Failed);
        assert_eq!(i.score_timeline(out, Priority::Background), 0);
    }

    #[test]
    fn the_timeline_rows_carry_the_level_or_none() {
        let e = env();
        let ids = e.import(&["photo_landscape.jpg"], None);
        let c = e.editor();
        let mut i = c.inner.borrow_mut();
        i.add_media(&ids);
        i.project
            .clips
            .push(Clip::title(TitleBackground::Black, Ticks::from_seconds(2)));
        i.sync_timeline();
        assert_eq!(i.clips_model.row_data(0).unwrap().sharpness, -1, "pending");
        e.run_jobs();
        assert!(i.pick_up_sharpness());
        i.sync_timeline();
        let photo = i.clips_model.row_data(0).unwrap();
        assert_eq!(photo.sharpness, Level::TooBlurry.index());
        assert!(photo.sharpness_score >= 0);
        assert_eq!(i.clips_model.row_data(1).unwrap().sharpness, -1);
    }
}
