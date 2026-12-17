//! Pure view logic for the editor: timeline geometry, selection semantics
//! and media-reference building. No Slint here.

mod collage;
pub(crate) mod monitor;
pub(crate) mod sharpness;
mod thumb;
pub(crate) mod transform_edit;

pub(crate) use collage::*;
pub(crate) use thumb::*;

use std::collections::{BTreeMap, BTreeSet};

use clipforge_core::music::song_spans;
use clipforge_core::timeline::{effective_overlap, placements, total_duration};
use clipforge_core::{
    Clip, ClipId, Command, MediaId, MediaRef, Project, RefKind, Ticks, Transform,
};
use clipforge_library::{MediaRecord, ProbeState};
use clipforge_media::MediaKind;

/// Pixels the pointer must move before a press on a clip or text becomes
/// a drag (a click with a little jitter must not move anything).
pub(crate) const DRAG_THRESHOLD: f32 = 4.0;

/// `dt` rounded to whole frames of `rate` (moves never create sub-frame
/// gaps or overlaps).
#[must_use]
pub(crate) fn whole_frames(dt: Ticks, rate: clipforge_core::FrameRate) -> Ticks {
    let frame = rate.frame_duration().flicks().max(1);
    let n = (dt.flicks() as f64 / frame as f64).round();
    #[allow(clippy::cast_possible_truncation)]
    Ticks::from_flicks(n as i64 * frame)
}

/// Default zoom.
pub(crate) const DEFAULT_PIXELS_PER_SECOND: f32 = 40.0;

/// Horizontal placement of a clip in the timeline strip.
#[derive(Copy, Clone, Debug, PartialEq)]
pub(crate) struct ClipBox {
    pub x: f32,
    pub width: f32,
    /// Pixels of overlap with the previous clip (transition), for the badge.
    pub overlap: f32,
}

/// Lays clips out on the time scale: x and width are time × zoom, so the
/// strip shows exactly where clips sit (zoom in to see very short ones).
#[must_use]
pub(crate) fn layout(clips: &[Clip], pixels_per_second: f32) -> Vec<ClipBox> {
    placements(clips)
        .iter()
        .enumerate()
        .map(|(i, p)| ClipBox {
            x: secs(p.start) * pixels_per_second,
            width: secs(p.duration()) * pixels_per_second,
            overlap: secs(effective_overlap(clips, i)) * pixels_per_second,
        })
        .collect()
}

/// Total width of the strip.
#[must_use]
pub(crate) fn strip_width(boxes: &[ClipBox]) -> f32 {
    boxes.last().map_or(0.0, |b| b.x + b.width)
}

/// Insertion index for a drop at pixel `x`: before the clip whose centre is
/// right of `x`, else at the end.
#[must_use]
pub(crate) fn drop_index(boxes: &[ClipBox], x: f32) -> usize {
    boxes
        .iter()
        .position(|b| x < b.x + b.width / 2.0)
        .unwrap_or(boxes.len())
}

/// Where a clip drag reorders: once the pointer passes the middle of a
/// clip outside the dragged clips' span, `Some(insert index)`; until then
/// `None` (the clips move in place).
#[must_use]
pub(crate) fn reorder_target(boxes: &[ClipBox], moving: &[usize], x: f32) -> Option<usize> {
    let (first, last) = (moving.iter().min()?, moving.iter().max()?);
    let to = drop_index(boxes, x);
    (to < *first || to > last + 1).then_some(to)
}

/// The reorder as one undo step; the moved clips attach to their new
/// neighbours (their transitions decide the overlap, like new clips).
#[must_use]
pub(crate) fn reorder_command(len: usize, moving: &[usize], to: usize) -> Option<Command> {
    let Some(Command::Reorder { order }) = Command::move_clips(len, moving, to) else {
        return None;
    };
    let entries = order
        .iter()
        .enumerate()
        .filter(|(_, o)| moving.contains(o))
        .map(|(i, _)| (i, None))
        .collect();
    Some(Command::Batch {
        commands: vec![Command::Reorder { order }, Command::SetOffsets { entries }],
    })
}

/// Index of the clip under pixel `x`, if any.
#[must_use]
pub(crate) fn clip_at_x(boxes: &[ClipBox], x: f32) -> Option<usize> {
    boxes.iter().rposition(|b| x >= b.x && x < b.x + b.width)
}

/// Timeline time for a pixel position along the strip (time is
/// proportional to pixels only between clip boundaries, so map within the
/// clip under the cursor).
#[must_use]
pub(crate) fn time_at_x(clips: &[Clip], boxes: &[ClipBox], x: f32) -> Ticks {
    let places = placements(clips);
    if boxes.is_empty() {
        return Ticks::ZERO;
    }
    let Some(i) = clip_at_x(boxes, x.max(0.0)) else {
        if x < 0.0 {
            return Ticks::ZERO;
        }
        // In a gap (or past the end): seconds counted from the clip before.
        let Some(k) = boxes.iter().rposition(|b| b.x + b.width <= x) else {
            return Ticks::ZERO;
        };
        let pps = boxes[k].width / secs(places[k].duration()).max(f32::EPSILON);
        let after = places[k].end
            + Ticks::from_seconds_f64(f64::from((x - boxes[k].x - boxes[k].width) / pps));
        let next_start = places.get(k + 1).map(|p| p.start);
        return next_start.map_or_else(|| after.min(places[k].end), |n| after.min(n));
    };
    let frac = ((x - boxes[i].x) / boxes[i].width).clamp(0.0, 1.0);
    let p = places[i];
    p.start + Ticks::from_seconds_f64(secs(p.duration()) as f64 * f64::from(frac))
}

/// Pixel position for a timeline time (inverse of [`time_at_x`]).
#[must_use]
pub(crate) fn x_at_time(clips: &[Clip], boxes: &[ClipBox], t: Ticks) -> f32 {
    let places = placements(clips);
    if places.is_empty() {
        return 0.0;
    }
    // The clip that starts latest at or before t owns the pixel mapping.
    let Some(i) = places.iter().rposition(|p| p.start <= t) else {
        return 0.0;
    };
    let p = places[i];
    let d = secs(p.duration());
    if t > p.end && d > 0.0 {
        // In the gap after clip i.
        return boxes[i].x + boxes[i].width + secs(t - p.end) * boxes[i].width / d;
    }
    let frac = if d > 0.0 {
        (secs(t - p.start) / d).clamp(0.0, 1.0)
    } else {
        0.0
    };
    boxes[i].x + frac * boxes[i].width
}

/// Shortest a photo or colour card may be trimmed to.
pub(crate) const MIN_STILL: Ticks = Ticks::from_millis(500);

/// The clips with `edited` lengths / sources, re-placed so clip `k` starts
/// at `starts[k]`. Offsets change only where a start, a length or the
/// previous clip's end changed; `None` when that layout is not possible
/// (a clip would start before 0 or overlap a neighbour by more than half
/// of either). Nothing else moves: that is the point.
fn placed(orig: &[Clip], edited: Vec<Clip>, starts: &[Ticks]) -> Option<Vec<Clip>> {
    let before = placements(orig);
    let mut clips = edited;
    for i in 0..clips.len() {
        let prev_end = if i == 0 {
            Ticks::ZERO
        } else {
            starts[i - 1] + clips[i - 1].duration()
        };
        let same = before[i].start == starts[i]
            && orig[i].duration() == clips[i].duration()
            && (i == 0
                || (before[i - 1].end == prev_end
                    && orig[i - 1].duration() == clips[i - 1].duration()));
        if !same {
            clips[i].offset = Some(starts[i] - prev_end);
        }
    }
    let after = placements(&clips);
    after
        .iter()
        .zip(starts)
        .all(|(p, s)| p.start == *s)
        .then_some(clips)
}

/// The furthest step towards `dt` that `attempt` accepts (the gesture
/// stops at a neighbour or a limit instead of pushing anything).
fn furthest(dt: Ticks, attempt: impl Fn(Ticks) -> Option<Vec<Clip>>) -> Option<Vec<Clip>> {
    if let Some(done) = attempt(dt) {
        return Some(done);
    }
    let sign = if dt < Ticks::ZERO { -1 } else { 1 };
    let (mut ok, mut bad) = (0i64, dt.flicks().abs());
    while bad - ok > 1 {
        let mid = ok + (bad - ok) / 2;
        if attempt(Ticks::from_flicks(sign * mid)).is_some() {
            ok = mid;
        } else {
            bad = mid;
        }
    }
    attempt(Ticks::from_flicks(sign * ok))
}

fn starts_of(clips: &[Clip]) -> Vec<Ticks> {
    placements(clips).iter().map(|p| p.start).collect()
}

/// Changes a clip's length by `delta` at its start (`left`) or end: a
/// video's in / out point within `natural`, a still's duration. `None`
/// below the minimum length or past the source.
fn resized(clip: &Clip, left: bool, delta: Ticks, natural: Option<Ticks>) -> Option<Clip> {
    let mut c = clip.clone();
    match clip.source {
        clipforge_core::ClipSource::Video {
            in_point,
            out_point,
        } => {
            let (i, o) = if left {
                (in_point - delta, out_point)
            } else {
                (in_point, out_point + delta)
            };
            if i < Ticks::ZERO || o - i < MIN_TRIM || natural.is_some_and(|n| o > n) {
                return None;
            }
            c.source = clipforge_core::ClipSource::Video {
                in_point: i,
                out_point: o,
            };
        }
        _ => {
            // A collage's `natural` is its shortest video.
            let len = clip.duration() + delta;
            if len < MIN_STILL || natural.is_some_and(|n| len > n) {
                return None;
            }
            c.set_still_duration(len);
        }
    }
    Some(c)
}

/// An edge drag of `dt` on clip `index`: only that edge moves (every
/// other clip stays where it is). The start edge moves the clip's start,
/// the end edge its end; the drag stops at the minimum length, the end of
/// the source, or where the overlap with a neighbour would pass half a
/// clip. `naturals[k]` is clip k's source length (videos) or longest
/// length (collages with videos).
#[must_use]
pub(crate) fn trim_in_place(
    clips: &[Clip],
    index: usize,
    left: bool,
    dt: Ticks,
    naturals: &[Option<Ticks>],
) -> Vec<Clip> {
    let Some(clip) = clips.get(index) else {
        return clips.to_vec();
    };
    let starts = starts_of(clips);
    let natural = naturals.get(index).copied().flatten();
    furthest(dt, |d| {
        // Dragging the start right by d shortens the clip by d.
        let delta = if left { Ticks::ZERO - d } else { d };
        let edited_clip = resized(clip, left, delta, natural)?;
        let mut edited = clips.to_vec();
        edited[index] = edited_clip;
        let mut s = starts.clone();
        if left {
            s[index] += d;
        }
        placed(clips, edited, &s)
    })
    .unwrap_or_else(|| clips.to_vec())
}

/// The clips at `indices` moved by `dt` together; the others stay. Stops
/// where a moved clip would overlap a neighbour by more than half a clip
/// or start before 0.
#[must_use]
pub(crate) fn move_in_place(clips: &[Clip], indices: &[usize], dt: Ticks) -> Vec<Clip> {
    let starts = starts_of(clips);
    furthest(dt, |d| {
        let mut s = starts.clone();
        for &i in indices {
            if let Some(v) = s.get_mut(i) {
                *v += d;
            }
        }
        placed(clips, clips.to_vec(), &s)
    })
    .unwrap_or_else(|| clips.to_vec())
}

/// Dragging the transition line of clip `index` by `dt`. While it blends
/// with the clip before, the line is that clip's end: it gets longer or
/// shorter and the overlap (the transition time) follows, nothing moves.
/// Otherwise (a fade in from black) only the fade time changes. At least
/// [`MIN_TRANSITION`].
#[must_use]
pub(crate) fn drag_transition(
    clips: &[Clip],
    index: usize,
    dt: Ticks,
    naturals: &[Option<Ticks>],
) -> Vec<Clip> {
    let Some(clip) = clips.get(index) else {
        return clips.to_vec();
    };
    let overlap = effective_overlap(clips, index);
    let starts = starts_of(clips);
    furthest(dt, |d| {
        let mut edited = clips.to_vec();
        if overlap > Ticks::ZERO {
            let now = overlap + d;
            if now < MIN_TRANSITION {
                return None;
            }
            let prev = index - 1;
            let natural = naturals.get(prev).copied().flatten();
            edited[prev] = resized(&clips[prev], false, d, natural)?;
            edited[index].transition_in.duration = now;
            placed(clips, edited, &starts)
        } else {
            let now = clip.transition_in.duration.min(clip.duration() / 2) + d;
            if now < MIN_TRANSITION || now > clip.duration() / 2 {
                return None;
            }
            edited[index].transition_in.duration = now;
            Some(edited)
        }
    })
    .unwrap_or_else(|| clips.to_vec())
}

/// Whether "Remove gaps" would change anything between the first and the
/// last of `indices`.
#[must_use]
pub(crate) fn has_gaps_between(clips: &[Clip], indices: &[usize]) -> bool {
    !close_gaps(clips, indices).is_empty()
}

/// "Remove gaps": the clips after the first selected one up to the last
/// selected one attach again, overlapping exactly by their transitions.
#[must_use]
pub(crate) fn close_gaps(clips: &[Clip], indices: &[usize]) -> Vec<(usize, Option<Ticks>)> {
    let (Some(&first), Some(&last)) = (indices.iter().min(), indices.iter().max()) else {
        return Vec::new();
    };
    (first + 1..=last.min(clips.len().saturating_sub(1)))
        .filter(|i| clips[*i].offset.is_some())
        .map(|i| (i, None))
        .collect()
}

fn secs(t: Ticks) -> f32 {
    t.as_seconds_f64() as f32
}

/// Direction of a keyboard reorder (Alt/Option + ←/→).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum Nudge {
    Earlier,
    Later,
}

/// The `to` for `Command::move_clips` that moves the selected clips one
/// position earlier or later. A scattered selection is gathered into a
/// block next to its first (earlier) or last (later) clip. `None` when the
/// block already sits at that edge.
#[must_use]
pub(crate) fn nudge_target(len: usize, indices: &[usize], dir: Nudge) -> Option<usize> {
    let valid = || indices.iter().copied().filter(|i| *i < len);
    let first = valid().min()?;
    let last = valid().max()?;
    match dir {
        Nudge::Earlier => first.checked_sub(1),
        Nudge::Later => (last + 1 < len).then_some(last + 2),
    }
}

/// Next (`forward`) or previous clip for ↑/↓. Without a focused clip, the
/// first or last clip. A stale index is clamped first.
#[must_use]
pub(crate) fn clip_nav(focus: Option<usize>, len: usize, forward: bool) -> Option<usize> {
    let last = len.checked_sub(1)?;
    Some(match focus {
        None if forward => 0,
        None => last,
        Some(f) if forward => (f.min(last) + 1).min(last),
        Some(f) => f.min(last).saturating_sub(1),
    })
}

/// Photo media of the clips right before and after the clip at
/// `playhead` (collages: every photo in them), without duplicates and
/// without media of the clip at the playhead. In a gap the clip before and
/// the clip after it count.
#[must_use]
pub(crate) fn neighbour_media(project: &Project, playhead: Ticks) -> Vec<MediaId> {
    let places = placements(&project.clips);
    let covering: Vec<usize> = places
        .iter()
        .filter(|p| p.start <= playhead && playhead < p.end)
        .map(|p| p.index)
        .collect();
    let (before, after) = match (covering.first(), covering.last()) {
        (Some(&first), Some(&last)) => (first.checked_sub(1), Some(last + 1)),
        _ => (
            places
                .iter()
                .rev()
                .find(|p| p.end <= playhead)
                .map(|p| p.index),
            places.iter().find(|p| p.start > playhead).map(|p| p.index),
        ),
    };
    let current: Vec<MediaId> = covering
        .iter()
        .flat_map(|&i| project.clips[i].media_ids())
        .collect();
    let mut out: Vec<MediaId> = Vec::new();
    for clip in before
        .into_iter()
        .chain(after)
        .filter_map(|i| project.clips.get(i))
    {
        for id in clip.media_ids() {
            let is_photo = project
                .media
                .get(&id)
                .is_some_and(|m| m.kind == RefKind::Photo);
            if is_photo && !current.contains(&id) && !out.contains(&id) {
                out.push(id);
            }
        }
    }
    out
}

/// Duplicate: copies of the clips at `indices` (in timeline order), placed
/// right after the last of them, as `InsertClips` entries.
#[must_use]
pub(crate) fn duplicate_entries(clips: &[Clip], indices: &[usize]) -> Vec<(usize, Clip)> {
    let mut sorted: Vec<usize> = indices
        .iter()
        .copied()
        .filter(|i| *i < clips.len())
        .collect();
    sorted.sort_unstable();
    sorted.dedup();
    let Some(&last) = sorted.last() else {
        return Vec::new();
    };
    sorted
        .iter()
        .enumerate()
        .map(|(k, &i)| (last + 1 + k, clips[i].duplicate()))
        .collect()
}

/// Selection with an anchor for shift-clicks and a keyboard focus.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Selection {
    pub ids: BTreeSet<ClipId>,
    pub anchor: Option<ClipId>,
    /// Keyboard focus; clicks move it too.
    pub focus: Option<ClipId>,
}

impl Selection {
    /// Applies a click on `index` with the given modifiers.
    pub(crate) fn click(&mut self, clips: &[Clip], index: usize, shift: bool, toggle: bool) {
        let Some(clicked) = clips.get(index).map(|c| c.id) else {
            return;
        };
        self.focus = Some(clicked);
        if shift {
            let anchor_idx = self
                .anchor
                .and_then(|a| clips.iter().position(|c| c.id == a))
                .unwrap_or(index);
            let (lo, hi) = if anchor_idx <= index {
                (anchor_idx, index)
            } else {
                (index, anchor_idx)
            };
            if !toggle {
                self.ids.clear();
            }
            self.ids.extend(clips[lo..=hi].iter().map(|c| c.id));
        } else if toggle {
            if !self.ids.remove(&clicked) {
                self.ids.insert(clicked);
            }
            self.anchor = Some(clicked);
        } else {
            self.ids.clear();
            self.ids.insert(clicked);
            self.anchor = Some(clicked);
        }
    }

    pub(crate) fn select_all(&mut self, clips: &[Clip]) {
        self.ids = clips.iter().map(|c| c.id).collect();
    }

    pub(crate) fn clear(&mut self) {
        self.ids.clear();
        self.anchor = None;
    }

    /// Moves keyboard focus to `index` without touching the selection.
    pub(crate) fn set_focus(&mut self, clips: &[Clip], index: usize) {
        if let Some(c) = clips.get(index) {
            self.focus = Some(c.id);
        }
    }

    #[must_use]
    pub(crate) fn focus_index(&self, clips: &[Clip]) -> Option<usize> {
        let f = self.focus?;
        clips.iter().position(|c| c.id == f)
    }

    /// Enter: flips the focused clip in or out of the selection.
    pub(crate) fn toggle_focused(&mut self, clips: &[Clip]) {
        if let Some(i) = self.focus_index(clips) {
            self.click(clips, i, false, true);
        }
    }

    /// Drops ids that no longer exist.
    pub(crate) fn retain_existing(&mut self, clips: &[Clip]) {
        let existing: BTreeSet<ClipId> = clips.iter().map(|c| c.id).collect();
        self.ids.retain(|id| existing.contains(id));
        if let Some(a) = self.anchor
            && !existing.contains(&a)
        {
            self.anchor = None;
        }
        if let Some(f) = self.focus
            && !existing.contains(&f)
        {
            self.focus = None;
        }
    }

    /// Selected clip indices in timeline order.
    #[must_use]
    pub(crate) fn indices(&self, clips: &[Clip]) -> Vec<usize> {
        clips
            .iter()
            .enumerate()
            .filter(|(_, c)| self.ids.contains(&c.id))
            .map(|(i, _)| i)
            .collect()
    }
}

/// The library's quarter turn as the project's.
#[must_use]
pub(crate) const fn quarter_of(r: clipforge_media::Rotation) -> clipforge_core::project::Quarter {
    use clipforge_core::project::Quarter;
    match r {
        clipforge_media::Rotation::None => Quarter::None,
        clipforge_media::Rotation::Cw90 => Quarter::Cw90,
        clipforge_media::Rotation::Cw180 => Quarter::Cw180,
        clipforge_media::Rotation::Cw270 => Quarter::Cw270,
    }
}

/// Builds a project media reference from a library record. Photos and
/// videos with a known duration can be placed on the timeline.
#[must_use]
pub(crate) fn media_ref_for(record: &MediaRecord) -> Option<MediaRef> {
    if record.probe != ProbeState::Done {
        return None;
    }
    let info = record.info.as_ref()?;
    let timed = info.duration.is_some_and(|d| d > Ticks::ZERO);
    let kind = match record.kind {
        MediaKind::Photo => RefKind::Photo,
        MediaKind::Video if timed => RefKind::Video,
        MediaKind::Audio if timed => RefKind::Audio,
        _ => return None,
    };
    Some(MediaRef {
        id: record.id,
        kind,
        path: record.path.clone(),
        fingerprint_hash: record.fingerprint.hash,
        size: record.fingerprint.size,
        pixel_size: info.display_size(),
        duration: if kind == RefKind::Photo {
            None
        } else {
            info.duration
        },
        // The user's fixes in the library win over the file (ADR-0013).
        captured_at_ms: record.captured_at_ms(),
        // Crop areas and cleaned copies are for photos (ADR-0022, ADR-0024).
        crop: if kind == RefKind::Photo {
            record.organise.crop
        } else {
            None
        },
        cleaned: if kind == RefKind::Photo {
            record.organise.cleaned.clone()
        } else {
            None
        },
        // HLG / PQ video. Gain-map photos show as SDR for now.
        hdr: kind == RefKind::Video
            && matches!(
                info.transfer,
                clipforge_media::ColorTransfer::Hlg | clipforge_media::ColorTransfer::Pq
            ),
        name: record.file_name(),
        rotate: quarter_of(record.extra_rotation()),
    })
}

/// What the library owns of a media reference (ADR-0013, ADR-0015): the
/// capture date, the rotation fix, the crop area and the cleaned copy. `Some` with the
/// project's copy updated from `fresh` when any of them differs.
#[must_use]
pub(crate) fn merge_library_fixes(own: &MediaRef, fresh: &MediaRef) -> Option<MediaRef> {
    let merged = MediaRef {
        captured_at_ms: fresh.captured_at_ms,
        rotate: fresh.rotate,
        crop: fresh.crop,
        cleaned: fresh.cleaned.clone(),
        ..own.clone()
    };
    (merged != *own).then_some(merged)
}

/// Brings the library's fixes into a project that was saved before they
/// were made (a crop area set while another project was open). Returns
/// how many references changed.
pub(crate) fn adopt_library_fixes(
    project: &mut Project,
    fresh: impl Fn(clipforge_core::MediaId) -> Option<MediaRef>,
) -> usize {
    let mut changed = 0;
    for r in project.media.values_mut() {
        if let Some(merged) = fresh(r.id).and_then(|f| merge_library_fixes(r, &f)) {
            *r = merged;
            changed += 1;
        }
    }
    changed
}

/// What undo or redo changed about one medium's library fixes. The outer
/// `Some` means "differs"; the inner value is the one in `after`
/// (None = removed).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct FixChange {
    pub(crate) id: MediaId,
    pub(crate) crop: Option<Option<clipforge_core::CropArea>>,
    pub(crate) cleaned: Option<Option<std::path::PathBuf>>,
}

/// Media whose crop area or cleaned copy differs between two media tables.
/// Only media present in both count.
#[must_use]
pub(crate) fn fix_changes(
    before: &BTreeMap<MediaId, MediaRef>,
    after: &BTreeMap<MediaId, MediaRef>,
) -> Vec<FixChange> {
    after
        .iter()
        .filter_map(|(id, r)| {
            let b = before.get(id)?;
            let crop = (b.crop != r.crop).then_some(r.crop);
            let cleaned = (b.cleaned != r.cleaned).then(|| r.cleaned.clone());
            (crop.is_some() || cleaned.is_some()).then_some(FixChange {
                id: *id,
                crop,
                cleaned,
            })
        })
        .collect()
}

/// New clips for `refs` using the project's defaults.
#[must_use]
pub(crate) fn clips_for(project: &Project, refs: &[MediaRef]) -> Vec<Clip> {
    refs.iter()
        .map(|r| {
            let mut c = match (r.kind, r.duration) {
                (RefKind::Video, Some(d)) => Clip::video(r.id, d),
                _ => Clip::photo(r.id, project.settings.default_photo_duration),
            };
            c.fit = project.settings.default_fit;
            c.transition_in = project.settings.default_transition;
            if c.is_photo() {
                c.motion = project.settings.default_motion;
            }
            c
        })
        .collect()
}

/// Indices of `targets` that are photos (motion only applies to photos).
#[must_use]
pub(crate) fn photo_targets(project: &Project, targets: &[usize]) -> Vec<usize> {
    targets
        .iter()
        .copied()
        .filter(|&i| project.clips.get(i).is_some_and(Clip::is_photo))
        .collect()
}

/// The inspector's transform fields as text: zoom %, x %, y %, angle °,
/// crop left, top, right, bottom % (#27).
#[must_use]
pub(crate) fn transform_fields(t: Transform) -> [String; 8] {
    [
        ((i64::from(t.zoom) + 50) / 100).to_string(),
        hundredths(i64::from(t.x)),
        hundredths(i64::from(t.y)),
        hundredths(i64::from(t.angle)),
        hundredths(i64::from(t.crop.left)),
        hundredths(i64::from(t.crop.top)),
        hundredths(i64::from(t.crop.right)),
        hundredths(i64::from(t.crop.bottom)),
    ]
}

/// `v / 100` with at most one decimal ("100", "12.5", "-3").
fn hundredths(v: i64) -> String {
    let tenths = (v as f64 / 10.0).round() as i64;
    if tenths % 10 == 0 {
        (tenths / 10).to_string()
    } else {
        let sign = if tenths < 0 { "-" } else { "" };
        let a = tenths.abs();
        format!("{sign}{}.{}", a / 10, a % 10)
    }
}

/// Applies a typed value to one transform field (0 zoom, 1 x, 2 y, 3 angle,
/// 4 crop left, 5 top, 6 right, 7 bottom). Accepts `,` or `.`, a trailing `%`
/// or `°`; the result is clamped. `None` for unreadable text.
#[must_use]
pub(crate) fn transform_with_field(t: Transform, field: usize, text: &str) -> Option<Transform> {
    let text = text.trim().trim_end_matches(['%', '°']).trim();
    let value: f64 = text.replace(',', ".").parse().ok()?;
    if !value.is_finite() {
        return None;
    }
    let fixed = (value * 100.0)
        .round()
        .clamp(f64::from(i32::MIN) / 2.0, f64::from(i32::MAX) / 2.0) as i32;
    let crop = |v: i32| u16::try_from(v.clamp(0, i32::from(u16::MAX))).unwrap_or(0);
    let mut t = t;
    match field {
        0 => t.zoom = u32::try_from(fixed).unwrap_or(0),
        1 => t.x = fixed,
        2 => t.y = fixed,
        3 => t.angle = fixed,
        4 => t.crop.left = crop(fixed),
        5 => t.crop.top = crop(fixed),
        6 => t.crop.right = crop(fixed),
        7 => t.crop.bottom = crop(fixed),
        _ => return None,
    }
    Some(t.clamped())
}

/// True if a transition of `duration` would be shortened on any target
/// because a neighbouring clip is too short (overlaps are capped at half of
/// either neighbour; the first clip's opening at half of itself).
#[must_use]
pub(crate) fn transition_capped(project: &Project, targets: &[usize], duration: Ticks) -> bool {
    let clips = &project.clips;
    targets.iter().any(|&i| {
        let Some(clip) = clips.get(i) else {
            return false;
        };
        let mut cap = clip.duration() / 2;
        if i > 0 {
            cap = cap.min(clips[i - 1].duration() / 2);
        }
        duration > cap
    })
}

/// When a clip's pictures were taken: its media's capture time (a collage:
/// its earliest picture); `None` for colour cards and undated media.
fn captured_ms(project: &Project, clip: &Clip) -> Option<i64> {
    clip.media_ids()
        .iter()
        .filter_map(|id| project.media.get(id).and_then(|m| m.captured_at_ms))
        .min()
}

/// A `Reorder` that puts the clips at `indices` in capture order within
/// the places they take now; clips without a date (colour cards, undated
/// media) keep theirs. `None` when nothing moves.
#[must_use]
pub(crate) fn sort_by_date(project: &Project, indices: &[usize]) -> Option<Command> {
    let mut dated: Vec<(usize, i64)> = indices
        .iter()
        .filter_map(|&i| Some((i, captured_ms(project, project.clips.get(i)?)?)))
        .collect();
    let mut places: Vec<usize> = dated.iter().map(|(i, _)| *i).collect();
    places.sort_unstable();
    dated.sort_by_key(|&(i, t)| (t, i));
    permute(project.clips.len(), &places, dated.iter().map(|(i, _)| *i))
}

/// A `Reorder` that reverses the clips at `indices` within their places.
#[must_use]
pub(crate) fn reverse_order(len: usize, indices: &[usize]) -> Option<Command> {
    let mut places: Vec<usize> = indices.iter().copied().filter(|&i| i < len).collect();
    places.sort_unstable();
    places.dedup();
    let reversed: Vec<usize> = places.iter().rev().copied().collect();
    permute(len, &places, reversed.into_iter())
}

/// `order[places[k]] = sources[k]`, the identity elsewhere.
fn permute(len: usize, places: &[usize], sources: impl Iterator<Item = usize>) -> Option<Command> {
    let mut order: Vec<usize> = (0..len).collect();
    for (&place, source) in places.iter().zip(sources) {
        order[place] = source;
    }
    (order.iter().enumerate().any(|(i, o)| i != *o)).then_some(Command::Reorder { order })
}

/// Where pasted clips go: after the last selected clip, else after the
/// clip under the playhead, else at the end.
#[must_use]
pub(crate) fn paste_index(clips: &[Clip], selected: &[usize], playhead: Ticks) -> usize {
    selected
        .iter()
        .max()
        .map_or_else(|| collage_insert_index(clips, playhead), |&i| i + 1)
}

/// Indices of the clips that show any of `ids` (collage cells too).
#[must_use]
pub(crate) fn clips_using(clips: &[Clip], ids: &[clipforge_core::MediaId]) -> Vec<usize> {
    clips
        .iter()
        .enumerate()
        .filter(|(_, c)| ids.iter().any(|id| c.uses(*id)))
        .map(|(i, _)| i)
        .collect()
}

/// A new transition length for the clips at `targets`, each keeping its
/// own kind (cuts have no length and are left out).
#[must_use]
pub(crate) fn transition_durations(
    clips: &[Clip],
    targets: &[usize],
    duration: Ticks,
) -> Vec<(usize, clipforge_core::Transition)> {
    targets
        .iter()
        .filter_map(|&i| {
            let t = clips.get(i)?.transition_in;
            (t.kind != clipforge_core::TransitionKind::Cut && t.duration != duration)
                .then_some((i, clipforge_core::Transition { duration, ..t }))
        })
        .collect()
}

/// What a timeline clip card shows besides its picture.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) struct ClipFlags {
    /// Index of the transition kind in `TransitionKind::ALL` (0 = cut).
    pub transition: i32,
    /// The clip is a photo with a Ken Burns movement.
    pub moving: bool,
}

#[must_use]
pub(crate) fn clip_flags(clip: &Clip) -> ClipFlags {
    ClipFlags {
        transition: i32::try_from(clip.transition_in.kind.index()).unwrap_or(0),
        moving: clip.is_photo() && clip.motion != clipforge_core::Motion::None,
    }
}

/// Library items split by where they go: photos and videos become clips,
/// audio becomes songs of the music track.
#[must_use]
pub(crate) fn split_songs(refs: Vec<MediaRef>) -> (Vec<MediaRef>, Vec<MediaRef>) {
    refs.into_iter().partition(|r| r.kind != RefKind::Audio)
}

/// One song on the music lane.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SongBlock {
    /// Index into `Music::songs`.
    pub song: usize,
    pub x: f32,
    pub width: f32,
    pub title: String,
    /// A second or later pass of a looped playlist.
    pub repeat: bool,
}

/// The music lane: song blocks on the strip's time scale, and where the
/// fade-out starts and the music ends (strip x).
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct MusicLane {
    pub blocks: Vec<SongBlock>,
    pub fade_x: f32,
    pub end_x: f32,
}

#[must_use]
pub(crate) fn music_lane(project: &Project, clips: &[Clip], boxes: &[ClipBox]) -> MusicLane {
    let show_end = total_duration(clips);
    let spans = song_spans(project, show_end);
    let mut seen = vec![false; project.music.songs.len()];
    let blocks: Vec<SongBlock> = spans
        .iter()
        .map(|s| {
            let x = x_at_time(clips, boxes, s.start);
            let end = x_at_time(clips, boxes, s.end());
            let repeat = seen.get(s.song).copied().unwrap_or(false);
            if let Some(v) = seen.get_mut(s.song) {
                *v = true;
            }
            SongBlock {
                song: s.song,
                x,
                width: (end - x).max(1.0),
                title: project
                    .media_ref(s.media)
                    .map(|m| m.name.clone())
                    .unwrap_or_default(),
                repeat,
            }
        })
        .collect();
    let end = spans.last().map_or(Ticks::ZERO, |s| s.end());
    let fade = project.music.fade_out.max(Ticks::ZERO).min(end);
    MusicLane {
        blocks,
        fade_x: x_at_time(clips, boxes, end - fade),
        end_x: x_at_time(clips, boxes, end),
    }
}

/// Shortest a trimmed clip may become.
pub(crate) const MIN_TRIM: Ticks = Ticks::from_millis(200);

/// Shortest transition the timeline line can be dragged to.
pub(crate) const MIN_TRANSITION: Ticks = Ticks::from_millis(100);

#[cfg(test)]
mod tests {
    use super::*;
    use clipforge_core::project::{Transition, TransitionKind};
    use clipforge_core::{Command, MediaId};

    fn photos(secs: &[i64]) -> Vec<Clip> {
        secs.iter()
            .map(|s| Clip::photo(MediaId::new(), Ticks::from_seconds(*s)))
            .collect()
    }

    fn record(kind: MediaKind, transfer: clipforge_media::ColorTransfer) -> MediaRecord {
        MediaRecord {
            id: MediaId::new(),
            path: "/m/clip.mov".into(),
            fingerprint: clipforge_library::Fingerprint { size: 1, hash: 2 },
            mtime_ms: 0,
            kind,
            cloud_state: clipforge_library::CloudState::Local,
            probe: ProbeState::Done,
            info: Some(clipforge_media::MediaInfo {
                kind,
                width: Some(1920),
                height: Some(1080),
                rotation: clipforge_media::Rotation::None,
                duration: (kind != MediaKind::Photo).then_some(Ticks::SECOND),
                frame_rate: None,
                has_audio: false,
                transfer,
                captured_at_ms: None,
                codec: "hevc".into(),
            }),
            added_at_ms: 0,
            organise: Default::default(),
            sharpness: None,
        }
    }

    fn starts(clips: &[Clip]) -> Vec<Ticks> {
        placements(clips).iter().map(|p| p.start).collect()
    }

    fn cut_photos(secs: &[i64]) -> Vec<Clip> {
        let mut c = photos(secs);
        for clip in &mut c {
            clip.transition_in = Transition::CUT;
        }
        c
    }

    fn fade(clip: &mut Clip, secs: i64) {
        clip.transition_in = Transition {
            kind: TransitionKind::CrossDissolve,
            duration: Ticks::from_seconds(secs),
        };
    }

    fn placed_at(mut c: Clip, secs: i64) -> Clip {
        c.offset = Some(Ticks::from_seconds(secs));
        c
    }

    const NONE: &[Option<Ticks>] = &[];

    #[test]
    fn a_gap_moves_the_box_right_and_maps_to_time() {
        let c = vec![
            cut_photos(&[2])[0].clone(),
            placed_at(cut_photos(&[2])[0].clone(), 1),
        ];
        let boxes = layout(&c, 40.0);
        assert!((boxes[1].x - 120.0).abs() < 0.01);
        assert_eq!(boxes[1].overlap, 0.0);
        // The middle of the gap is 2.5 s, and back.
        let t = time_at_x(&c, &boxes, 100.0);
        assert_eq!(t, Ticks::from_millis(2500));
        assert!((x_at_time(&c, &boxes, t) - 100.0).abs() < 0.01);
    }

    #[test]
    fn trimming_the_end_moves_nothing_else() {
        let c = cut_photos(&[4, 2, 2]);
        let out = trim_in_place(&c, 0, false, Ticks::from_seconds(-1), NONE);
        assert_eq!(out[0].duration(), Ticks::from_seconds(3));
        assert_eq!(starts(&out), starts(&c));
    }

    #[test]
    fn a_crossfaded_neighbour_stays_put_and_its_overlap_changes() {
        let mut c = cut_photos(&[4, 4, 4]);
        fade(&mut c[1], 1);
        // End of clip 0 one second shorter: the overlap is gone, a touch.
        let out = trim_in_place(&c, 0, false, Ticks::from_seconds(-1), NONE);
        assert_eq!(starts(&out), starts(&c));
        assert_eq!(effective_overlap(&out, 1), Ticks::ZERO);
        // Start of clip 1 later by 0.5 s: the overlap halves, the end stays.
        let out = trim_in_place(&c, 1, true, Ticks::from_millis(500), NONE);
        assert_eq!(starts(&out)[1], starts(&c)[1] + Ticks::from_millis(500));
        assert_eq!(placements(&out)[1].end, placements(&c)[1].end);
        assert_eq!(starts(&out)[2], starts(&c)[2]);
        assert_eq!(effective_overlap(&out, 1), Ticks::from_millis(500));
    }

    #[test]
    fn extending_stops_at_half_the_neighbour_instead_of_pushing() {
        let c = cut_photos(&[3, 2, 2]);
        // Clip 1 starts at 3 s; clip 0 can grow into it by at most 1 s.
        let out = trim_in_place(&c, 0, false, Ticks::from_seconds(5), NONE);
        assert_eq!(starts(&out), starts(&c));
        assert_eq!(out[0].duration(), Ticks::from_seconds(4));
        assert_eq!(effective_overlap(&out, 1), Ticks::SECOND);
    }

    #[test]
    fn photos_do_not_get_shorter_than_half_a_second() {
        let c = cut_photos(&[2]);
        let out = trim_in_place(&c, 0, false, Ticks::from_seconds(-5), NONE);
        assert_eq!(out[0].duration(), MIN_STILL);
        let out = trim_in_place(&c, 0, true, Ticks::from_seconds(5), NONE);
        assert_eq!(out[0].duration(), MIN_STILL);
        assert_eq!(placements(&out)[0].end, Ticks::from_seconds(2));
    }

    #[test]
    fn video_edges_trim_within_the_source() {
        let mut v = Clip::video(MediaId::new(), Ticks::from_seconds(10));
        v.transition_in = Transition::CUT;
        let c = vec![v];
        let n = [Some(Ticks::from_seconds(10))];
        let out = trim_in_place(&c, 0, true, Ticks::from_seconds(2), &n);
        assert_eq!(starts(&out)[0], Ticks::from_seconds(2));
        assert_eq!(out[0].duration(), Ticks::from_seconds(8));
        let out = trim_in_place(&c, 0, false, Ticks::from_seconds(5), &n);
        assert_eq!(out[0].duration(), Ticks::from_seconds(10));
        let out = trim_in_place(&c, 0, true, Ticks::from_seconds(-5), &n);
        assert_eq!(
            out[0].duration(),
            Ticks::from_seconds(10),
            "not before the source start"
        );
    }

    #[test]
    fn moving_one_or_several_clips_leaves_the_others() {
        let c = cut_photos(&[2, 2, 2, 2]);
        let one = move_in_place(&c, &[1], Ticks::from_millis(500));
        assert_eq!(starts(&one)[1], Ticks::from_millis(2_500));
        assert_eq!(starts(&one)[2], starts(&c)[2]);
        assert_eq!(starts(&one)[0], starts(&c)[0]);
        // Several at once move together.
        let two = move_in_place(&c, &[1, 3], Ticks::from_millis(500));
        assert_eq!(starts(&two)[1], Ticks::from_millis(2_500));
        assert_eq!(starts(&two)[3], Ticks::from_millis(6_500));
        assert_eq!(starts(&two)[2], starts(&c)[2]);
        // A move stops at half the neighbour (here 1 s into clip 2).
        let far = move_in_place(&c, &[1], Ticks::from_seconds(9));
        assert_eq!(starts(&far)[1], Ticks::from_seconds(3));
        assert_eq!(starts(&far)[2], starts(&c)[2]);
        // And not before the start of the show.
        let early = move_in_place(&c, &[0], Ticks::from_seconds(-3));
        assert_eq!(early, c);
    }

    #[test]
    fn the_transition_line_is_the_previous_clips_end() {
        let mut c = cut_photos(&[4, 4, 4]);
        fade(&mut c[1], 1);
        let out = drag_transition(&c, 1, Ticks::from_millis(500), NONE);
        assert_eq!(starts(&out), starts(&c), "nothing moves");
        assert_eq!(out[0].duration(), Ticks::from_millis(4_500));
        assert_eq!(effective_overlap(&out, 1), Ticks::from_millis(1_500));
        assert_eq!(out[1].transition_in.duration, Ticks::from_millis(1_500));
        // Not below the minimum.
        let out = drag_transition(&c, 1, Ticks::from_seconds(-3), NONE);
        assert_eq!(effective_overlap(&out, 1), MIN_TRANSITION);
        // A fade in from black only changes its time.
        let mut d = cut_photos(&[4]);
        fade(&mut d[0], 1);
        let out = drag_transition(&d, 0, Ticks::from_millis(500), NONE);
        assert_eq!(out[0].transition_in.duration, Ticks::from_millis(1_500));
        assert_eq!(out[0].duration(), Ticks::from_seconds(4));
    }

    #[test]
    fn remove_gaps_attaches_only_between_the_selected_clips() {
        let mut c = cut_photos(&[1, 1, 1, 1]);
        for clip in &mut c[1..] {
            clip.offset = Some(Ticks::SECOND);
        }
        assert!(has_gaps_between(&c, &[0, 2]));
        assert!(!has_gaps_between(&c, &[1]));
        assert_eq!(close_gaps(&c, &[2, 0]), vec![(1, None), (2, None)]);
    }

    #[test]
    fn hlg_and_pq_videos_are_marked_hdr() {
        use clipforge_media::ColorTransfer as T;
        let hdr = |kind, t| media_ref_for(&record(kind, t)).unwrap().hdr;
        assert!(hdr(MediaKind::Video, T::Hlg));
        assert!(hdr(MediaKind::Video, T::Pq));
        assert!(!hdr(MediaKind::Video, T::Sdr));
        assert!(!hdr(MediaKind::Photo, T::GainMap));
    }

    #[test]
    fn duplicates_go_right_after_the_last_selected_clip_in_order() {
        let clips = photos(&[1, 2, 3, 4]);
        let e = duplicate_entries(&clips, &[2, 0, 2]);
        assert_eq!(e.iter().map(|(at, _)| *at).collect::<Vec<_>>(), [3, 4]);
        assert_eq!(e[0].1.media, clips[0].media, "timeline order kept");
        assert_eq!(e[1].1.media, clips[2].media);
        assert!(
            e.iter().all(|(_, c)| clips.iter().all(|o| o.id != c.id)),
            "new ids"
        );
        assert!(duplicate_entries(&clips, &[]).is_empty());
        assert!(duplicate_entries(&clips, &[9]).is_empty());
    }

    #[test]
    fn layout_is_exactly_proportional() {
        let clips = photos(&[4, 1, 10]);
        let b = layout(&clips, 40.0);
        assert_eq!(
            b[0],
            ClipBox {
                x: 0.0,
                width: 160.0,
                overlap: 0.0
            }
        );
        assert_eq!(
            b[1],
            ClipBox {
                x: 160.0,
                width: 40.0,
                overlap: 0.0
            },
            "no minimum width: the strip is the time scale"
        );
        assert_eq!(b[2].x, 200.0);
        assert_eq!(strip_width(&b), 600.0);
        assert!(layout(&[], 40.0).is_empty());
    }

    #[test]
    fn transitions_pull_clips_left() {
        let mut clips = photos(&[4, 4]);
        clips[1].transition_in = Transition {
            kind: TransitionKind::CrossDissolve,
            duration: Ticks::SECOND,
        };
        let b = layout(&clips, 40.0);
        assert_eq!(b[1].x, 120.0);
        assert_eq!(b[1].overlap, 40.0);
    }

    #[test]
    fn drop_index_and_hit_testing() {
        let clips = photos(&[2, 2, 2]);
        let b = layout(&clips, 40.0); // widths 80
        assert_eq!(drop_index(&b, -5.0), 0);
        assert_eq!(drop_index(&b, 39.0), 0);
        assert_eq!(drop_index(&b, 41.0), 1);
        assert_eq!(drop_index(&b, 199.0), 2);
        assert_eq!(drop_index(&b, 200.0), 3, "exactly at a centre goes after");
        assert_eq!(drop_index(&b, 1000.0), 3);
        assert_eq!(clip_at_x(&b, 0.0), Some(0));
        assert_eq!(clip_at_x(&b, 79.9), Some(0));
        assert_eq!(clip_at_x(&b, 80.0), Some(1));
        assert_eq!(clip_at_x(&b, 240.0), None);
    }

    #[test]
    fn time_and_pixels_round_trip() {
        let clips = photos(&[4, 1]);
        let b = layout(&clips, 40.0); // 160 px + 40 px
        assert_eq!(time_at_x(&clips, &b, 80.0), Ticks::from_seconds(2));
        assert_eq!(x_at_time(&clips, &b, Ticks::from_seconds(2)), 80.0);
        // Half way through the short clip = 4.5 s.
        let t = time_at_x(&clips, &b, 180.0);
        assert!((t.as_seconds_f64() - 4.5).abs() < 0.01);
        assert!((x_at_time(&clips, &b, t) - 180.0).abs() < 0.5);
        assert_eq!(time_at_x(&clips, &b, -10.0), Ticks::ZERO);
        assert_eq!(time_at_x(&clips, &b, 10_000.0), Ticks::from_seconds(5));
        assert_eq!(time_at_x(&[], &[], 10.0), Ticks::ZERO);
    }

    #[test]
    fn selection_click_semantics() {
        let clips = photos(&[1, 1, 1, 1, 1]);
        let mut s = Selection::default();
        s.click(&clips, 1, false, false);
        assert_eq!(s.indices(&clips), [1]);
        s.click(&clips, 3, true, false);
        assert_eq!(s.indices(&clips), [1, 2, 3], "shift extends from anchor");
        s.click(&clips, 0, false, true);
        assert_eq!(s.indices(&clips), [0, 1, 2, 3], "toggle adds");
        s.click(&clips, 2, false, true);
        assert_eq!(s.indices(&clips), [0, 1, 3], "toggle removes");
        s.click(&clips, 4, false, false);
        assert_eq!(s.indices(&clips), [4]);
        s.click(&clips, 9, false, false);
        assert_eq!(s.indices(&clips), [4], "out of range is ignored");
        s.select_all(&clips);
        assert_eq!(s.indices(&clips).len(), 5);
        let fewer = &clips[..2];
        s.retain_existing(fewer);
        assert_eq!(s.indices(fewer), [0, 1]);
        s.clear();
        assert!(s.ids.is_empty());
    }

    #[test]
    fn fix_changes_lists_only_changed_crop_areas() {
        let f = clipforge_core::CropArea {
            x: 1_000,
            y: 1_000,
            width: 4_000,
            height: 3_000,
        };
        let g = clipforge_core::CropArea {
            x: 2_000,
            y: 3_000,
            width: 5_000,
            height: 4_000,
        };
        let mk = |crop, rotate| MediaRef {
            crop,
            rotate,
            ..MediaRef::new(MediaId::new(), RefKind::Photo, "/a")
        };
        let q = clipforge_core::project::Quarter::None;
        let (a, b, c, d) = (mk(None, q), mk(Some(f), q), mk(Some(f), q), mk(None, q));
        let before: BTreeMap<_, _> = [&a, &b, &c, &d]
            .iter()
            .map(|r| (r.id, (*r).clone()))
            .collect();
        let mut after = before.clone();
        after.get_mut(&a.id).unwrap().crop = Some(g);
        after.get_mut(&b.id).unwrap().crop = Some(g);
        after.get_mut(&c.id).unwrap().crop = None;
        let mut got = fix_changes(&before, &after);
        got.sort_by_key(|c| c.id);
        let fix = |id, crop| FixChange {
            id,
            crop: Some(crop),
            cleaned: None,
        };
        let mut want = vec![fix(a.id, Some(g)), fix(b.id, Some(g)), fix(c.id, None)];
        want.sort_by_key(|c| c.id);
        assert_eq!(got, want);
        assert!(fix_changes(&before, &before).is_empty());
        let mut turned = before.clone();
        turned.get_mut(&d.id).unwrap().rotate = clipforge_core::project::Quarter::Cw90;
        assert!(fix_changes(&before, &turned).is_empty(), "rotation alone");
        let mut cleaned = before.clone();
        let png = std::path::PathBuf::from("/cleaned/x.png");
        cleaned.get_mut(&d.id).unwrap().cleaned = Some(png.clone());
        assert_eq!(
            fix_changes(&before, &cleaned),
            [FixChange {
                id: d.id,
                crop: None,
                cleaned: Some(Some(png)),
            }]
        );
    }

    #[test]
    fn clips_for_take_project_defaults() {
        let mut p = Project::new();
        p.settings.default_photo_duration = Ticks::from_seconds(7);
        p.settings.default_fit = clipforge_core::Fit::Cover;
        let r = MediaRef {
            pixel_size: Some((10, 10)),
            ..MediaRef::new(MediaId::new(), RefKind::Photo, "/a")
        };
        p.settings.default_motion = clipforge_core::Motion::ZoomOut;
        let c = clips_for(&p, std::slice::from_ref(&r));
        assert_eq!(c[0].duration(), Ticks::from_seconds(7));
        assert_eq!(
            c[0].motion,
            clipforge_core::Motion::ZoomOut,
            "photos get the default motion"
        );
        assert_eq!(c[0].fit, clipforge_core::Fit::Cover);
        let v = MediaRef {
            kind: RefKind::Video,
            duration: Some(Ticks::from_seconds(12)),
            ..r
        };
        let c = clips_for(&p, &[v]);
        assert!(!c[0].is_photo());
        assert_eq!(
            c[0].motion,
            clipforge_core::Motion::None,
            "videos never get motion"
        );
        assert_eq!(c[0].duration(), Ticks::from_seconds(12));
    }

    fn mixed_project() -> Project {
        let mut p = Project::new();
        let photo = MediaRef {
            pixel_size: Some((10, 10)),
            ..MediaRef::new(MediaId::new(), RefKind::Photo, "/p")
        };
        let video = MediaRef {
            id: MediaId::new(),
            kind: RefKind::Video,
            duration: Some(Ticks::from_seconds(8)),
            ..photo.clone()
        };
        let entries = vec![
            (0, Clip::photo(photo.id, Ticks::from_seconds(4))),
            (1, Clip::video(video.id, Ticks::from_seconds(8))),
            (2, Clip::photo(photo.id, Ticks::from_seconds(1))),
            (3, Clip::photo(photo.id, Ticks::from_seconds(4))),
        ];
        clipforge_core::Command::InsertClips {
            entries,
            media: vec![photo, video],
        }
        .apply(&mut p)
        .unwrap();
        p
    }

    #[test]
    fn transform_fields_format_identity() {
        assert_eq!(
            transform_fields(Transform::IDENTITY),
            ["100", "0", "0", "0", "0", "0", "0", "0"]
        );
    }

    #[test]
    fn transform_fields_round_zoom_to_whole_percent() {
        let z = |zoom| Transform {
            zoom,
            ..Transform::IDENTITY
        };
        assert_eq!(transform_fields(z(15_050))[0], "151");
        assert_eq!(transform_fields(z(15_049))[0], "150");
    }

    #[test]
    fn transform_fields_format_fractions() {
        let t = Transform {
            x: 1_250,
            angle: -4_550,
            ..Transform::IDENTITY
        };
        let f = transform_fields(t);
        assert_eq!(f[1], "12.5");
        assert_eq!(f[3], "-45.5");
    }

    #[test]
    fn typed_values_parse_with_comma_percent_and_degree() {
        let id = Transform::IDENTITY;
        assert_eq!(
            transform_with_field(id, 0, "150 %").map(|t| t.zoom),
            Some(15_000)
        );
        assert_eq!(
            transform_with_field(id, 1, "12,5").map(|t| t.x),
            Some(1_250)
        );
        assert_eq!(
            transform_with_field(id, 3, "-30°").map(|t| t.angle),
            Some(-3_000)
        );
        assert_eq!(
            transform_with_field(id, 4, "10").map(|t| t.crop.left),
            Some(1_000)
        );
        assert_eq!(transform_with_field(id, 0, "abc"), None);
        assert_eq!(transform_with_field(id, 0, ""), None);
    }

    #[test]
    fn typed_values_are_clamped() {
        let id = Transform::IDENTITY;
        assert_eq!(
            transform_with_field(id, 0, "5000").map(|t| t.zoom),
            Some(100_000)
        );
        assert_eq!(
            transform_with_field(id, 0, "-5").map(|t| t.zoom),
            Some(Transform::ZOOM_MIN)
        );
        assert_eq!(
            transform_with_field(id, 4, "99").map(|t| t.crop.left),
            Some(9_500)
        );
    }

    #[test]
    fn photo_targets_skip_videos() {
        let p = mixed_project();
        assert_eq!(photo_targets(&p, &[0, 1, 2, 3]), [0, 2, 3]);
        assert_eq!(photo_targets(&p, &[1]), Vec::<usize>::new());
        assert_eq!(
            photo_targets(&p, &[9]),
            Vec::<usize>::new(),
            "stale index ignored"
        );
    }

    #[test]
    fn capped_transition_is_reported_when_a_neighbour_is_too_short() {
        let p = mixed_project();
        // Clip 3 follows the 1 s photo: anything over 0.5 s is shortened.
        assert!(transition_capped(&p, &[3], Ticks::from_millis(800)));
        // Clip 2 itself is 1 s long.
        assert!(transition_capped(&p, &[2], Ticks::from_millis(600)));
        // First clip: capped by its own half only.
        assert!(transition_capped(&p, &[0], Ticks::from_millis(2_500)));
    }

    #[test]
    fn uncapped_transition_is_not_reported() {
        let p = mixed_project();
        assert!(!transition_capped(&p, &[1], Ticks::SECOND));
        assert!(!transition_capped(&p, &[0, 1], Ticks::from_millis(2_000)));
        assert!(!transition_capped(&p, &[], Ticks::from_seconds(10)));
    }

    #[test]
    fn clip_view_flags_follow_motion_and_transition() {
        let mut p = mixed_project();
        assert_eq!(
            clip_flags(&p.clips[0]),
            ClipFlags {
                transition: 0,
                moving: false
            }
        );
        p.clips[0].motion = clipforge_core::Motion::PanLeft;
        p.clips[0].transition_in = Transition {
            kind: TransitionKind::SlideUp,
            duration: Ticks::SECOND,
        };
        assert_eq!(
            clip_flags(&p.clips[0]),
            ClipFlags {
                transition: 6,
                moving: true
            }
        );
        p.clips[1].motion = clipforge_core::Motion::ZoomIn;
        assert!(
            !clip_flags(&p.clips[1]).moving,
            "videos never show the motion badge"
        );
    }
    #[test]
    fn nudge_left_and_right_move_the_block_by_one() {
        // Block [2, 3] of 6 clips.
        assert_eq!(nudge_target(6, &[2, 3], Nudge::Earlier), Some(1));
        assert_eq!(nudge_target(6, &[2, 3], Nudge::Later), Some(5));
        let Some(Command::Reorder { order }) = Command::move_clips(6, &[2, 3], 1) else {
            panic!("earlier must reorder");
        };
        assert_eq!(order, vec![0, 2, 3, 1, 4, 5]);
        let Some(Command::Reorder { order }) = Command::move_clips(6, &[2, 3], 5) else {
            panic!("later must reorder");
        };
        assert_eq!(order, vec![0, 1, 4, 2, 3, 5]);
    }

    #[test]
    fn nudge_at_the_edges_is_none() {
        assert_eq!(nudge_target(4, &[0], Nudge::Earlier), None);
        assert_eq!(nudge_target(4, &[3], Nudge::Later), None);
        assert_eq!(nudge_target(4, &[2, 3], Nudge::Later), None);
        assert_eq!(nudge_target(4, &[], Nudge::Later), None);
        assert_eq!(nudge_target(4, &[9], Nudge::Earlier), None, "stale index");
        // Second to last moves to the end.
        assert_eq!(nudge_target(4, &[2], Nudge::Later), Some(4));
    }

    #[test]
    fn nudge_gathers_a_scattered_selection() {
        // [1, 4] of 6, earlier: the block lands before the clip preceding the
        // first selected one.
        let to = nudge_target(6, &[1, 4], Nudge::Earlier);
        assert_eq!(to, Some(0));
        let Some(Command::Reorder { order }) = Command::move_clips(6, &[1, 4], 0) else {
            panic!("must reorder");
        };
        assert_eq!(order, vec![1, 4, 0, 2, 3, 5]);
        // Later: after the clip following the last selected one.
        assert_eq!(nudge_target(6, &[1, 4], Nudge::Later), Some(6));
    }

    fn nb_project(clips: Vec<Clip>, media: &[(MediaId, RefKind)]) -> Project {
        let mut p = Project::new();
        for (id, kind) in media {
            p.media.insert(*id, MediaRef::new(*id, *kind, "/m/x"));
        }
        p.clips = clips;
        p
    }

    /// Five cut photos of 2 s each; the playhead in the middle of `at`.
    fn five(at: usize) -> (Project, Vec<MediaId>, Ticks) {
        let mut clips = cut_photos(&[2, 2, 2, 2, 2]);
        let ids: Vec<MediaId> = (0..5).map(|_| MediaId::new()).collect();
        for (c, id) in clips.iter_mut().zip(&ids) {
            c.media = *id;
        }
        let media: Vec<_> = ids.iter().map(|i| (*i, RefKind::Photo)).collect();
        let t = Ticks::from_seconds(2 * at as i64 + 1);
        (nb_project(clips, &media), ids, t)
    }

    #[test]
    fn neighbours_are_the_clips_before_and_after() {
        let (p, ids, t) = five(2);
        assert_eq!(neighbour_media(&p, t), vec![ids[1], ids[3]]);
    }

    #[test]
    fn neighbours_at_the_ends() {
        let (p, ids, t) = five(0);
        assert_eq!(neighbour_media(&p, t), vec![ids[1]]);
        let (p, ids, t) = five(4);
        assert_eq!(neighbour_media(&p, t), vec![ids[3]]);
    }

    #[test]
    fn neighbours_skip_videos_and_titles_and_expand_collages() {
        let (a, v, c1, c2) = (
            MediaId::new(),
            MediaId::new(),
            MediaId::new(),
            MediaId::new(),
        );
        let cur = MediaId::new();
        let mut clips = vec![
            Clip::video(v, Ticks::from_seconds(2)),
            Clip::photo(cur, Ticks::from_seconds(2)),
            Clip::collage(
                clipforge_core::Collage {
                    layout: clipforge_core::CollageLayout::TwoSideBySide,
                    slots: vec![c1, v, c2],
                    background: Default::default(),
                    spacing: Default::default(),
                    framing: Vec::new(),
                },
                Ticks::from_seconds(2),
            ),
            Clip::photo(a, Ticks::from_seconds(2)),
        ];
        for c in &mut clips {
            c.transition_in = Transition::CUT;
        }
        let media = [
            (a, RefKind::Photo),
            (v, RefKind::Video),
            (c1, RefKind::Photo),
            (c2, RefKind::Photo),
            (cur, RefKind::Photo),
        ];
        let p = nb_project(clips.clone(), &media);
        // Before is the video: nothing; after is the collage's photos.
        assert_eq!(neighbour_media(&p, Ticks::from_seconds(3)), vec![c1, c2]);
        // A title neighbour contributes nothing.
        let mut clips2 = clips;
        clips2[2] = Clip::title(
            clipforge_core::project::TitleBackground::Black,
            Ticks::from_seconds(2),
        );
        clips2[2].transition_in = Transition::CUT;
        let p = nb_project(clips2, &media);
        assert!(neighbour_media(&p, Ticks::from_seconds(3)).is_empty());
    }

    #[test]
    fn neighbours_in_a_gap() {
        let (mut p, ids, _) = five(0);
        p.clips[2].offset = Some(Ticks::from_seconds(2));
        // Clip 1 ends at 4 s, clip 2 starts at 6 s.
        assert_eq!(
            neighbour_media(&p, Ticks::from_seconds(5)),
            vec![ids[1], ids[2]]
        );
    }

    #[test]
    fn no_duplicates_with_the_current_photo() {
        let (mut p, ids, _) = five(0);
        p.clips[0].media = ids[1];
        p.clips[2].media = ids[1];
        p.clips[1].media = ids[3];
        p.clips[3].media = ids[3];
        // Playhead in clip 1: neighbours use ids[1] twice, current is ids[3].
        assert_eq!(neighbour_media(&p, Ticks::from_seconds(3)), vec![ids[1]]);
    }

    #[test]
    fn clip_nav_clamps_at_both_ends() {
        assert_eq!(clip_nav(None, 0, true), None, "empty timeline");
        assert_eq!(clip_nav(None, 3, true), Some(0), "no focus yet: first clip");
        assert_eq!(
            clip_nav(None, 3, false),
            Some(2),
            "no focus yet going back: last clip"
        );
        assert_eq!(clip_nav(Some(0), 3, false), Some(0));
        assert_eq!(clip_nav(Some(1), 3, true), Some(2));
        assert_eq!(clip_nav(Some(2), 3, true), Some(2));
        assert_eq!(
            clip_nav(Some(7), 3, false),
            Some(1),
            "stale index clamps, then moves"
        );
    }

    #[test]
    fn timeline_focus_follows_clicks_and_survives_removal() {
        let clips = photos(&[1, 1, 1, 1]);
        let mut sel = Selection::default();
        sel.click(&clips, 2, false, false);
        assert_eq!(sel.focus_index(&clips), Some(2));
        sel.set_focus(&clips, 3);
        assert_eq!(sel.focus_index(&clips), Some(3));
        assert_eq!(sel.indices(&clips), vec![2], "focus alone does not select");
        sel.toggle_focused(&clips);
        assert_eq!(sel.indices(&clips), vec![2, 3]);
        let fewer = clips[..3].to_vec();
        sel.retain_existing(&fewer);
        assert_eq!(sel.focus_index(&fewer), None, "focused clip removed");
    }

    fn audio(secs: i64, name: &str) -> MediaRef {
        MediaRef {
            duration: Some(Ticks::from_seconds(secs)),
            name: name.into(),
            ..MediaRef::new(MediaId::new(), RefKind::Audio, "/a")
        }
    }

    fn photo_project(secs: &[i64]) -> Project {
        let mut p = Project::new();
        let m = MediaRef {
            kind: RefKind::Photo,
            duration: None,
            name: "IMG_1.jpg".into(),
            captured_at_ms: Some(1_720_000_000_000),
            hdr: false,
            ..audio(0, "")
        };
        Command::InsertClips {
            entries: secs
                .iter()
                .enumerate()
                .map(|(i, s)| (i, Clip::photo(m.id, Ticks::from_seconds(*s))))
                .collect(),
            media: vec![m],
        }
        .apply(&mut p)
        .unwrap();
        p
    }

    fn with_songs(mut p: Project, songs: &[(i64, &str)]) -> Project {
        let refs: Vec<MediaRef> = songs.iter().map(|(s, n)| audio(*s, n)).collect();
        let music = clipforge_core::Music {
            songs: refs
                .iter()
                .map(|r| clipforge_core::Song::new(r.id))
                .collect(),
            ..clipforge_core::Music::default()
        };
        Command::SetMusic { music, media: refs }
            .apply(&mut p)
            .unwrap();
        p
    }

    #[test]
    fn song_blocks_follow_the_playlist_and_mark_repeats() {
        let p = with_songs(
            photo_project(&[4, 4, 4, 4, 4]),
            &[(7, "a.mp3"), (5, "b.mp3")],
        );
        let boxes = layout(&p.clips, 20.0);
        let lane = music_lane(&p, &p.clips, &boxes);
        let summary: Vec<(usize, f32, f32, bool)> = lane
            .blocks
            .iter()
            .map(|b| (b.song, b.x, b.width, b.repeat))
            .collect();
        assert_eq!(
            summary,
            vec![
                (0, 0.0, 140.0, false),
                (1, 140.0, 100.0, false),
                (0, 240.0, 140.0, true),
                (1, 380.0, 20.0, true),
            ]
        );
        assert_eq!(lane.blocks[0].title, "a.mp3");
        assert!((lane.end_x - 400.0).abs() < 1e-3);
        assert!((lane.fade_x - 340.0).abs() < 1e-3, "3 s fade out");
    }

    #[test]
    fn song_blocks_are_empty_without_songs() {
        let p = photo_project(&[4]);
        let lane = music_lane(&p, &p.clips, &layout(&p.clips, 10.0));
        assert!(lane.blocks.is_empty());
        let p = with_songs(Project::new(), &[(7, "a.mp3")]);
        assert!(
            music_lane(&p, &p.clips, &[]).blocks.is_empty(),
            "no clips, no show"
        );
    }

    #[test]
    fn library_ids_split_into_clips_and_songs() {
        let p = photo_project(&[4]);
        let photo = p.media.values().next().unwrap().clone();
        let (clips, songs) = split_songs(vec![audio(3, "s"), photo.clone(), audio(4, "t")]);
        assert_eq!(clips, vec![photo]);
        assert_eq!(songs.len(), 2);
    }

    #[test]
    fn title_background_colours_match_the_renderer() {
        use clipforge_core::project::TitleBackground;
        let theme = include_str!("../ui/theme.slint");
        for (bg, token) in TitleBackground::ALL
            .iter()
            .zip(["black", "charcoal", "blue", "red", "white"])
        {
            let key = format!("title-bg-{token}: #");
            let at = theme.find(&key).unwrap_or_else(|| panic!("{key} missing")) + key.len();
            let hex = &theme[at..at + 6];
            let rgb = [0, 2, 4].map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap());
            assert_eq!(rgb, clipforge_render::title_rgb(*bg), "{token}");
        }
    }

    #[test]
    fn dragging_past_the_middle_of_another_clip_reorders() {
        let c = cut_photos(&[2, 2, 2, 2]); // boxes 80 px wide at 40 px/s
        let b = layout(&c, 40.0);
        assert_eq!(
            reorder_target(&b, &[1], 110.0),
            None,
            "inside its own space"
        );
        assert_eq!(
            reorder_target(&b, &[1], 190.0),
            None,
            "not past the middle yet"
        );
        assert_eq!(reorder_target(&b, &[1], 210.0), Some(3));
        assert_eq!(reorder_target(&b, &[1], 10.0), Some(0));
        assert_eq!(
            reorder_target(&b, &[1, 2], 230.0),
            None,
            "within the dragged span"
        );
        assert_eq!(reorder_target(&b, &[], 10.0), None);
    }

    #[test]
    fn a_reorder_is_one_step_and_attaches_the_moved_clips() {
        let mut p = Project::new();
        let m = MediaRef {
            pixel_size: Some((10, 10)),
            name: "p".into(),
            ..MediaRef::new(MediaId::new(), RefKind::Photo, "/p.jpg")
        };
        p.media.insert(m.id, m.clone());
        for s in [1, 2, 3] {
            p.clips.push(Clip::photo(m.id, Ticks::from_seconds(s)));
        }
        p.clips[0].offset = Some(Ticks::SECOND);
        let ids: Vec<ClipId> = p.clips.iter().map(|c| c.id).collect();
        let cmd = reorder_command(3, &[0], 3).unwrap();
        let inv = cmd.apply(&mut p).unwrap();
        assert_eq!(p.clips[2].id, ids[0], "moved to the end");
        assert_eq!(p.clips[2].offset, None, "attached to its new neighbour");
        inv.apply(&mut p).unwrap();
        assert_eq!(p.clips[0].id, ids[0]);
        assert_eq!(p.clips[0].offset, Some(Ticks::SECOND));
        assert!(reorder_command(3, &[1], 1).is_none());
    }

    #[test]
    fn media_refs_carry_the_crop_area_and_cleaned_copy_of_photos_only() {
        let mut photo = record(MediaKind::Photo, clipforge_media::ColorTransfer::Sdr);
        let f = clipforge_core::CropArea {
            x: 1_000,
            y: 2_000,
            width: 5_000,
            height: 4_000,
        };
        let c = std::path::PathBuf::from("/cleaned/a.png");
        photo.organise.crop = Some(f);
        photo.organise.cleaned = Some(c.clone());
        let r = media_ref_for(&photo).unwrap();
        assert_eq!((r.crop, r.cleaned), (Some(f), Some(c.clone())));
        let mut video = record(MediaKind::Video, clipforge_media::ColorTransfer::Sdr);
        video.organise.crop = Some(f);
        video.organise.cleaned = Some(c);
        let r = media_ref_for(&video).unwrap();
        assert_eq!((r.crop, r.cleaned), (None, None));
    }

    #[test]
    fn merging_library_fixes_copies_crop_and_cleaned() {
        let id = MediaId::new();
        let own = MediaRef::new(id, RefKind::Photo, "/a");
        let f = clipforge_core::CropArea {
            x: 0,
            y: 0,
            width: 5_000,
            height: 5_000,
        };
        let fresh = MediaRef {
            crop: Some(f),
            cleaned: Some("/c.png".into()),
            ..MediaRef::new(id, RefKind::Photo, "/a")
        };
        let m = merge_library_fixes(&own, &fresh).unwrap();
        assert_eq!(
            (m.crop, m.cleaned.as_deref()),
            (Some(f), Some(std::path::Path::new("/c.png")))
        );
        let mut p = Project::new();
        p.media.insert(id, own);
        assert_eq!(adopt_library_fixes(&mut p, |_| Some(fresh.clone())), 1);
        assert_eq!(p.media[&id].crop, Some(f));
        assert_eq!(adopt_library_fixes(&mut p, |_| Some(fresh.clone())), 0);
    }

    #[test]
    fn a_new_transition_length_keeps_every_clips_own_kind() {
        let mut clips = photos(&[3, 3, 3]);
        clips[1].transition_in = Transition {
            kind: TransitionKind::WipeLeft,
            duration: Ticks::SECOND,
        };
        clips[2].transition_in = Transition {
            kind: TransitionKind::Zoom,
            duration: Ticks::SECOND,
        };
        let e = transition_durations(&clips, &[0, 1, 2], Ticks::from_millis(500));
        assert_eq!(e.len(), 2, "the cut is left out");
        assert_eq!(e[0].1.kind, TransitionKind::WipeLeft);
        assert_eq!(e[1].1.kind, TransitionKind::Zoom);
        assert!(e.iter().all(|(_, t)| t.duration == Ticks::from_millis(500)));
    }

    #[test]
    fn moves_snap_to_whole_frames() {
        let rate = clipforge_core::FrameRate::default();
        let frame = rate.frame_duration();
        assert_eq!(
            whole_frames(Ticks::from_flicks(frame.flicks() / 3), rate),
            Ticks::ZERO
        );
        assert_eq!(
            whole_frames(frame + Ticks::from_flicks(frame.flicks() * 2 / 3), rate),
            frame * 2
        );
        assert_eq!(whole_frames(Ticks::ZERO - frame, rate), Ticks::ZERO - frame);
    }

    #[test]
    fn show_in_timeline_finds_clips_and_collage_cells() {
        let clips = photos(&[1, 1, 1]);
        let wanted = clips[2].media;
        let mut with_collage = clips.clone();
        with_collage.push(Clip::collage(
            clipforge_core::Collage {
                layout: clipforge_core::CollageLayout::TwoSideBySide,
                slots: vec![clips[0].media, wanted],
                background: Default::default(),
                spacing: Default::default(),
                framing: Vec::new(),
            },
            Ticks::SECOND,
        ));
        assert_eq!(clips_using(&with_collage, &[wanted]), vec![2, 3]);
        assert!(clips_using(&with_collage, &[clipforge_core::MediaId::new()]).is_empty());
    }

    #[test]
    fn selected_clips_sort_by_date_and_reverse_within_their_places() {
        let mut p = Project::new();
        let mut refs = Vec::new();
        for (k, t) in [Some(30), Some(10), None, Some(20)].iter().enumerate() {
            let m = MediaRef {
                captured_at_ms: *t,
                ..MediaRef::new(MediaId::new(), RefKind::Photo, format!("/{k}.jpg"))
            };
            p.media.insert(m.id, m.clone());
            refs.push(m);
        }
        p.clips = refs
            .iter()
            .map(|r| Clip::photo(r.id, Ticks::SECOND))
            .collect();
        p.clips.push(Clip::title(Default::default(), Ticks::SECOND));
        let before: Vec<_> = p.clips.iter().map(|c| c.id).collect();
        // All selected: dated clips sort, the undated photo and the card stay.
        let cmd = sort_by_date(&p, &[0, 1, 2, 3, 4]).unwrap();
        cmd.apply(&mut p).unwrap();
        let after: Vec<_> = p.clips.iter().map(|c| c.id).collect();
        assert_eq!(
            after,
            vec![before[1], before[3], before[2], before[0], before[4]]
        );
        assert!(sort_by_date(&p, &[0, 1, 3]).is_none(), "already in order");
        // Reverse only the first two.
        let cmd = reverse_order(p.clips.len(), &[1, 0]).unwrap();
        cmd.apply(&mut p).unwrap();
        assert_eq!(p.clips[0].id, before[3]);
        assert!(reverse_order(p.clips.len(), &[2]).is_none());
        assert_eq!(paste_index(&p.clips, &[1, 3], Ticks::ZERO), 4);
        assert_eq!(paste_index(&p.clips, &[], Ticks::from_millis(1_500)), 2);
    }
}
