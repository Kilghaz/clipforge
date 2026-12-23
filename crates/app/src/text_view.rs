//! Pure view logic for the text track (docs/ux/decisions/m5b-text-track.md):
//! lane layout, preview geometry and the drag gestures. No Slint here.

use clipforge_core::text::{
    FRAME_UNITS, MAX_LANES, TextAnimation, TextItem, TextStyle, first_free_lane, lane_free,
};
use clipforge_core::timeline::{Placement, frame_at, placements};
use clipforge_core::{Clip, Ticks};

use crate::editor_view::{ClipBox, x_at_time};

mod drag;
pub(crate) use drag::*;

/// Snap distance, in frame units.
pub(crate) const SNAP_UNITS: i32 = 120;
/// Safe margin from the frame edges (5 %), in frame units.
pub(crate) const SAFE_MARGIN: i32 = 500;
/// Length of a new text.
pub(crate) const NEW_TEXT_DURATION: Ticks = Ticks::from_seconds(4);

mod compact;
pub(crate) use compact::*;

/// One text on the lane.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct TextBlock {
    pub index: usize,
    pub x: f32,
    pub width: f32,
    pub row: usize,
    /// First line of the text.
    pub title: String,
}

/// Blocks on the strip's x scale and the number of rows in use (≥ 1).
#[must_use]
pub(crate) fn text_blocks(
    texts: &[TextItem],
    clips: &[Clip],
    boxes: &[ClipBox],
) -> (Vec<TextBlock>, usize) {
    let blocks = texts
        .iter()
        .enumerate()
        .map(|(i, t)| {
            let x = x_at_time(clips, boxes, t.start);
            let end = x_at_time(clips, boxes, t.end());
            TextBlock {
                index: i,
                x,
                width: (end - x).max(24.0),
                row: usize::from(t.lane),
                title: t.text.lines().next().unwrap_or_default().to_owned(),
            }
        })
        .collect();
    let used = texts
        .iter()
        .map(|t| usize::from(t.lane) + 1)
        .max()
        .unwrap_or(1);
    (blocks, used)
}

/// What a pointer drag on the preview does.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum TextGesture {
    Move,
    /// A side handle: change the wrap width around the centre.
    Width {
        left: bool,
    },
    /// A corner handle: scale font size and width.
    Scale,
}

impl TextGesture {
    /// From the Slint handle code: 0 move, 1 left side, 2 right side,
    /// 3 corner.
    #[must_use]
    pub(crate) fn from_code(code: i32) -> TextGesture {
        match code {
            1 => TextGesture::Width { left: true },
            2 => TextGesture::Width { left: false },
            3 => TextGesture::Scale,
            _ => TextGesture::Move,
        }
    }
}

/// Snap guides shown while moving: where the vertical and horizontal
/// guide lines are (frame units), if any.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Guides {
    pub x: Option<i32>,
    pub y: Option<i32>,
}

/// Snapping for a moved text: its centre to the frame centre or another
/// text's centre, its box edges to the 5 % safe margin. `half` is half the
/// text box (frame units), `others` the centres of the other visible texts.
/// Returns the correction to apply and the guides to show.
#[must_use]
pub(crate) fn snap(
    moved: &TextItem,
    half: (i32, i32),
    others: &[(i32, i32)],
) -> (i32, i32, Guides) {
    let pick = |pos: i32, half: i32, others: &mut dyn Iterator<Item = i32>| -> (i32, Option<i32>) {
        // (centre to snap to, where the guide line goes)
        let mut candidates = vec![
            (FRAME_UNITS / 2, FRAME_UNITS / 2),
            (SAFE_MARGIN + half, SAFE_MARGIN),
            (FRAME_UNITS - SAFE_MARGIN - half, FRAME_UNITS - SAFE_MARGIN),
        ];
        candidates.extend(others.map(|o| (o, o)));
        candidates
            .into_iter()
            .map(|(c, g)| ((c - pos).abs(), c, g))
            .filter(|(d, _, _)| *d <= SNAP_UNITS)
            .min_by_key(|(d, _, _)| *d)
            .map_or((0, None), |(_, c, g)| (c - pos, Some(g)))
    };
    let (dx, gx) = pick(moved.x, half.0, &mut others.iter().map(|o| o.0));
    let (dy, gy) = pick(moved.y, half.1, &mut others.iter().map(|o| o.1));
    (dx, dy, Guides { x: gx, y: gy })
}

/// Keyboard navigation on the text lane: the next / previous text in time
/// order from `focus` (the first / last one without a focus).
#[must_use]
pub(crate) fn text_nav(texts: &[TextItem], focus: Option<usize>, forward: bool) -> Option<usize> {
    let mut order: Vec<usize> = (0..texts.len()).collect();
    order.sort_by_key(|&i| (texts[i].start, i));
    let pos = focus.and_then(|f| order.iter().position(|&i| i == f));
    match (pos, forward) {
        (None, true) => order.first().copied(),
        (None, false) => order.last().copied(),
        (Some(p), true) => order.get(p + 1).or(order.get(p)).copied(),
        (Some(p), false) => order.get(p.saturating_sub(1)).copied(),
    }
}

/// Applies a preview drag from `start` to `now` (pointer positions as
/// fractions of the picture, 0..1) to `orig`. `aspect` is width / height
/// of the frame (for the scale gesture's distances).
#[must_use]
#[allow(clippy::cast_possible_truncation)]
pub(crate) fn apply_gesture(
    orig: &TextItem,
    gesture: TextGesture,
    start: (f32, f32),
    now: (f32, f32),
    aspect: f32,
) -> (TextItem, Guides) {
    let units = |f: f32| (f * FRAME_UNITS as f32).round() as i32;
    let mut t = orig.clone();
    let guides = Guides::default();
    match gesture {
        TextGesture::Move => {
            // Snapping is applied afterwards, to the whole selection (`snap`).
            t.x = orig.x + units(now.0 - start.0);
            t.y = orig.y + units(now.1 - start.1);
        }
        TextGesture::Width { left } => {
            let dx = units(now.0 - start.0);
            let grow = if left { -dx } else { dx };
            t.width = (orig.width + 2 * grow).clamp(TextItem::MIN_WIDTH, FRAME_UNITS * 2);
        }
        TextGesture::Scale => {
            let centre = (
                orig.x as f32 / FRAME_UNITS as f32,
                orig.y as f32 / FRAME_UNITS as f32,
            );
            let dist = |p: (f32, f32)| {
                let dx = (p.0 - centre.0) * aspect;
                let dy = p.1 - centre.1;
                (dx * dx + dy * dy).sqrt()
            };
            let d0 = dist(start);
            if d0 > 1e-4 {
                let s = dist(now) / d0;
                let points = (f32::from(orig.style.points) * s).round().clamp(
                    f32::from(TextStyle::MIN_POINTS),
                    f32::from(TextStyle::MAX_POINTS),
                );
                // Keep width and size in proportion, limited like the size.
                let s = points / f32::from(orig.style.points);
                t.style.points = points as u16;
                t.width = ((orig.width as f32 * s).round() as i32)
                    .clamp(TextItem::MIN_WIDTH, FRAME_UNITS * 2);
            }
        }
    }
    (t, guides)
}

/// Nudges a text by `(dx, dy)` in frame units (arrow keys).
#[must_use]
pub(crate) fn nudge(orig: &TextItem, dx: i32, dy: i32) -> TextItem {
    TextItem {
        x: orig.x + dx,
        y: orig.y + dy,
        ..orig.clone()
    }
}

/// What a drag on the text lane does.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum LaneGesture {
    Move,
    Start,
    End,
}

impl LaneGesture {
    /// From the Slint code: 0 body, 1 left edge, 2 right edge.
    #[must_use]
    pub(crate) fn from_code(code: i32) -> LaneGesture {
        match code {
            1 => LaneGesture::Start,
            2 => LaneGesture::End,
            _ => LaneGesture::Move,
        }
    }
}

/// Applies a time delta from a lane drag, keeping the start ≥ 0 and the
/// length ≥ the minimum.
#[must_use]
pub(crate) fn lane_drag(orig: &TextItem, gesture: LaneGesture, dt: Ticks) -> TextItem {
    let mut t = orig.clone();
    match gesture {
        LaneGesture::Move => t.start = (orig.start + dt).max(Ticks::ZERO),
        LaneGesture::Start => {
            let latest = orig.end() - TextItem::MIN_DURATION;
            t.start = (orig.start + dt).clamp(Ticks::ZERO, latest);
            t.duration = orig.end() - t.start;
        }
        LaneGesture::End => {
            t.duration = (orig.duration + dt).max(TextItem::MIN_DURATION);
        }
    }
    t
}

/// Clamps a lane drag's time delta so no dragged text runs into a text of
/// its lane that is not dragged (they stop at their neighbours) and none
/// starts before 0. `moving` are the dragged texts as they were.
#[must_use]
pub(crate) fn clamp_lane_drag(
    texts: &[TextItem],
    moving: &[(usize, TextItem)],
    gesture: LaneGesture,
    dt: Ticks,
) -> Ticks {
    let ids: Vec<usize> = moving.iter().map(|(i, _)| *i).collect();
    let mut dt = dt;
    for (_, orig) in moving {
        let others = texts
            .iter()
            .enumerate()
            .filter(|(i, t)| t.lane == orig.lane && !ids.contains(i))
            .map(|(_, t)| t);
        // Room on either side of the text as it was.
        let left = others
            .clone()
            .filter(|t| t.end() <= orig.start)
            .map(TextItem::end)
            .max()
            .unwrap_or(Ticks::ZERO);
        let right = others
            .filter(|t| t.start >= orig.end())
            .map(|t| t.start)
            .min();
        match gesture {
            LaneGesture::Move => {
                dt = dt.max(left - orig.start);
                if let Some(r) = right {
                    dt = dt.min(r - orig.end());
                }
            }
            LaneGesture::Start => dt = dt.max(left - orig.start),
            LaneGesture::End => {
                if let Some(r) = right {
                    dt = dt.min(r - orig.end());
                }
            }
        }
    }
    dt
}

/// New lanes for the dragged texts shifted by `delta` lanes, if every one
/// of them fits there (in range and free over its time); `None` keeps them.
#[must_use]
pub(crate) fn shift_lanes(
    texts: &[TextItem],
    moving: &[(usize, TextItem)],
    delta: i32,
) -> Option<Vec<u8>> {
    let ids: Vec<usize> = moving.iter().map(|(i, _)| *i).collect();
    moving
        .iter()
        .map(|(_, t)| {
            let lane = u8::try_from(i32::from(t.lane) + delta).ok()?;
            (lane < MAX_LANES && lane_free(texts, lane, t.start, t.end(), &ids)).then_some(lane)
        })
        .collect()
}

/// Font families for the picker's query: those starting with it first,
/// then those containing it (case-insensitive), each group in list order.
#[must_use]
pub(crate) fn font_matches(families: &[String], query: &str) -> Vec<String> {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return families.to_vec();
    }
    let (mut starts, mut contains) = (Vec::new(), Vec::new());
    for f in families {
        let lower = f.to_lowercase();
        if lower.starts_with(&q) {
            starts.push(f.clone());
        } else if lower.contains(&q) {
            contains.push(f.clone());
        }
    }
    starts.extend(contains);
    starts
}

/// A new text at the playhead (or at 0 past the end of the show).
#[must_use]
pub(crate) fn new_text(
    text: &str,
    playhead: Ticks,
    show_end: Ticks,
    texts: &[TextItem],
) -> TextItem {
    let start = if playhead < show_end {
        playhead
    } else {
        Ticks::ZERO
    };
    new_text_at(text, start, texts)
}

/// A new text at `start` in the first lane that is free for it, styled,
/// placed and animated like the text added last (so captions match).
#[must_use]
pub(crate) fn new_text_at(text: &str, start: Ticks, texts: &[TextItem]) -> TextItem {
    let mut item = TextItem::new(text, start, NEW_TEXT_DURATION);
    if let Some(last) = texts.last() {
        item.style = last.style.clone();
        (item.x, item.y, item.width) = (last.x, last.y, last.width);
        (item.enter, item.exit) = (last.enter, last.exit);
    }
    item.lane = first_free_lane(texts, start, item.end());
    item
}

/// A new text fitted to the clip it is put on (the one showing at its
/// start): it starts and ends with the clip. Over a gap or past the clips it
/// keeps its own length. In `lane` if that is free, else the first free one.
#[must_use]
pub(crate) fn on_clip(
    mut item: TextItem,
    lane: Option<u8>,
    clips: &[Clip],
    texts: &[TextItem],
) -> TextItem {
    if let Some(p) = clip_at(clips, item.start) {
        item.start = p.start;
        item.duration = p.duration().max(TextItem::MIN_DURATION);
    }
    item.lane = lane
        .filter(|l| lane_free(texts, *l, item.start, item.end(), &[]))
        .unwrap_or_else(|| first_free_lane(texts, item.start, item.end()));
    item
}

/// Where the clip showing at `t` sits (the incoming one in a transition).
#[must_use]
pub(crate) fn clip_at(clips: &[Clip], t: Ticks) -> Option<Placement> {
    let at = frame_at(clips, t)?;
    placements(clips).get(at.current.0).copied()
}

/// Px beside a clip that still mean the clip ("Add text here").
const CLIP_REACH: f32 = 48.0;

/// The start of the clip whose start or end is closest to strip x, when `x`
/// lies beside the clips but within [`CLIP_REACH`] of one. `None` on a clip.
#[must_use]
pub(crate) fn clip_near(clips: &[Clip], boxes: &[ClipBox], x: f32) -> Option<Ticks> {
    let distance = |b: &ClipBox| (b.x - x).max(x - (b.x + b.width)).max(0.0);
    let (i, d) = boxes
        .iter()
        .map(distance)
        .enumerate()
        .min_by(|a, b| a.1.total_cmp(&b.1))?;
    (d > 0.0 && d <= CLIP_REACH)
        .then(|| placements(clips).get(i).map(|p| p.start))
        .flatten()
}

/// How a text looks and moves, without its wording, time and place: what
/// "Copy text style" takes and "Paste text style" gives.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TextLook {
    style: TextStyle,
    enter: TextAnimation,
    exit: TextAnimation,
}

impl TextLook {
    #[must_use]
    pub(crate) fn of(text: &TextItem) -> TextLook {
        TextLook {
            style: text.style.clone(),
            enter: text.enter,
            exit: text.exit,
        }
    }

    /// `SetTexts` entries giving the texts at `indices` this look; texts
    /// that already have it are left out (empty: nothing to do).
    #[must_use]
    pub(crate) fn entries(&self, texts: &[TextItem], indices: &[usize]) -> Vec<(usize, TextItem)> {
        indices
            .iter()
            .filter_map(|&i| {
                let t = texts.get(i)?;
                let after = TextItem {
                    style: self.style.clone(),
                    enter: self.enter,
                    exit: self.exit,
                    ..t.clone()
                };
                (after != *t).then_some((i, after))
            })
            .collect()
    }
}

/// The texts from `a` to `b` in time order (both included): a Shift-click
/// range on the text lane.
#[must_use]
pub(crate) fn time_range(texts: &[TextItem], a: usize, b: usize) -> Vec<usize> {
    let mut order: Vec<usize> = (0..texts.len()).collect();
    order.sort_by_key(|&i| (texts[i].start, i));
    let (Some(pa), Some(pb)) = (
        order.iter().position(|&i| i == a),
        order.iter().position(|&i| i == b),
    ) else {
        return Vec::new();
    };
    order[pa.min(pb)..=pa.max(pb)].to_vec()
}

/// The texts at `indices` moved by `delta` in time (not before 0); a text
/// whose lane is taken at its new time goes to the first free lane.
#[must_use]
pub(crate) fn moved_in_time(
    texts: &[TextItem],
    indices: &[usize],
    delta: Ticks,
) -> Vec<(usize, TextItem)> {
    let mut all = texts.to_vec();
    let mut out = Vec::new();
    for &i in indices {
        let Some(t) = all.get(i) else { continue };
        let mut t = t.clone();
        t.start = (t.start + delta).max(Ticks::ZERO);
        if !lane_free(&all, t.lane, t.start, t.end(), indices) {
            let others: Vec<TextItem> = all
                .iter()
                .enumerate()
                .filter(|(k, _)| *k != i)
                .map(|(_, o)| o.clone())
                .collect();
            t.lane = first_free_lane(&others, t.start, t.end());
        }
        all[i] = t.clone();
        out.push((i, t));
    }
    out
}

/// Texts moved or resized in time by `command` lose their anchor, so the
/// project anchors them to what they sit on now (moving a text is
/// independent of its old clip); style and position edits keep it.
#[must_use]
pub(crate) fn reanchor_moved(
    texts: &[TextItem],
    command: clipforge_core::Command,
) -> clipforge_core::Command {
    use clipforge_core::Command;
    match command {
        Command::SetTexts { entries } => Command::SetTexts {
            entries: entries
                .into_iter()
                .map(|(i, mut t)| {
                    let moved = texts
                        .iter()
                        .find(|o| o.id == t.id)
                        .is_none_or(|o| o.start != t.start || o.duration != t.duration);
                    if moved {
                        t.anchor = None;
                    }
                    (i, t)
                })
                .collect(),
        },
        Command::Batch { commands } => Command::Batch {
            commands: commands
                .into_iter()
                .map(|c| reanchor_moved(texts, c))
                .collect(),
        },
        other => other,
    }
}

mod edge_snap;
pub(crate) use edge_snap::*;

#[cfg(test)]
mod tests {
    use super::*;
    use clipforge_core::MediaId;

    fn text(start: i64, secs: i64) -> TextItem {
        TextItem::new(
            "A\nB",
            Ticks::from_seconds(start),
            Ticks::from_seconds(secs),
        )
    }

    #[test]
    fn a_new_text_looks_like_the_last_one_added() {
        let mut last = text(0, 2);
        last.style.points = 96;
        last.style.bold = true;
        last.y = 8_500;
        last.width = 6_000;
        last.enter.duration = Ticks::from_seconds(1);
        let first = text(10, 2);
        let item = new_text_at("New", Ticks::from_seconds(20), &[first, last.clone()]);
        assert_eq!(item.style, last.style);
        assert_eq!((item.x, item.y, item.width), (last.x, last.y, last.width));
        assert_eq!(item.enter, last.enter);
        assert_eq!(item.text, "New");
        assert_ne!(item.id, last.id);
        let fresh = new_text_at("New", Ticks::ZERO, &[]);
        assert_eq!(
            fresh.style,
            TextItem::new("", Ticks::ZERO, Ticks::ZERO).style
        );
    }

    fn in_lane(start: i64, secs: i64, lane: u8) -> TextItem {
        let mut t = text(start, secs);
        t.lane = lane;
        t
    }

    #[test]
    fn a_dragged_text_stops_at_its_neighbours_in_the_lane() {
        let s = Ticks::from_seconds;
        // Lane 0: 0–2, [4–6 dragged], 9–10; lane 1: 6–8 does not block.
        let texts = vec![
            in_lane(0, 2, 0),
            in_lane(4, 2, 0),
            in_lane(9, 1, 0),
            in_lane(6, 2, 1),
        ];
        let moving = vec![(1, texts[1].clone())];
        assert_eq!(
            clamp_lane_drag(&texts, &moving, LaneGesture::Move, s(10)),
            s(3),
            "stops at 9"
        );
        assert_eq!(
            clamp_lane_drag(&texts, &moving, LaneGesture::Move, s(-9)),
            s(-2),
            "stops at 2"
        );
        assert_eq!(
            clamp_lane_drag(&texts, &moving, LaneGesture::Move, s(1)),
            s(1)
        );
        assert_eq!(
            clamp_lane_drag(&texts, &moving, LaneGesture::End, s(9)),
            s(3)
        );
        assert_eq!(
            clamp_lane_drag(&texts, &moving, LaneGesture::Start, s(-9)),
            s(-2)
        );
        // Two dragged texts in formation: the tighter limit wins.
        let both = vec![(0, texts[0].clone()), (1, texts[1].clone())];
        assert_eq!(
            clamp_lane_drag(&texts, &both, LaneGesture::Move, s(-5)),
            Ticks::ZERO,
            "0 stops at the start"
        );
    }

    #[test]
    fn texts_change_lanes_only_where_they_fit() {
        let texts = vec![in_lane(0, 4, 0), in_lane(2, 4, 1), in_lane(8, 2, 1)];
        let moving = vec![(0, texts[0].clone())];
        assert_eq!(
            shift_lanes(&texts, &moving, 1),
            None,
            "lane 1 is taken at 2–4"
        );
        assert_eq!(shift_lanes(&texts, &moving, 2), Some(vec![2]));
        assert_eq!(
            shift_lanes(&texts, &moving, -1),
            None,
            "no lane above the top"
        );
        let last = vec![(2, texts[2].clone())];
        assert_eq!(shift_lanes(&texts, &last, -1), Some(vec![0]));
        assert_eq!(shift_lanes(&texts, &last, i32::from(MAX_LANES)), None);
    }

    #[test]
    fn new_texts_go_to_the_first_free_lane() {
        let texts = vec![in_lane(0, 10, 0), in_lane(0, 3, 1)];
        assert_eq!(new_text_at("x", Ticks::from_seconds(1), &texts).lane, 2);
        assert_eq!(new_text_at("x", Ticks::from_seconds(4), &texts).lane, 1);
        assert_eq!(new_text_at("x", Ticks::from_seconds(20), &texts).lane, 0);
    }

    #[test]
    fn text_blocks_follow_the_strip_scale() {
        let clips: Vec<Clip> = (0..3)
            .map(|_| Clip::photo(MediaId::new(), Ticks::from_seconds(4)))
            .collect();
        let boxes = crate::editor_view::layout(&clips, 20.0);
        let (blocks, rows) = text_blocks(&[text(2, 4), in_lane(3, 1, 1)], &clips, &boxes);
        assert_eq!(
            (blocks[0].x, blocks[0].width, blocks[0].row),
            (40.0, 80.0, 0)
        );
        assert_eq!(blocks[0].title, "A");
        assert_eq!(
            (blocks[1].x, blocks[1].width, blocks[1].row),
            (60.0, 24.0, 1),
            "min width"
        );
        assert_eq!(rows, 2);
        assert_eq!(text_blocks(&[], &clips, &boxes).1, 1);
    }

    #[test]
    fn drag_moves_by_the_pointer_delta_and_snaps_to_centre() {
        let mut t = text(0, 4);
        t.x = 2_000;
        t.y = 8_000;
        let (m, _) = apply_gesture(&t, TextGesture::Move, (0.2, 0.8), (0.3, 0.7), 16.0 / 9.0);
        assert_eq!((m.x, m.y), (3_000, 7_000));
        assert_eq!(m.style, t.style, "moving changes nothing else");
        assert_eq!(snap(&m, (1_000, 300), &[]), (0, 0, Guides::default()));
        let (m, _) = apply_gesture(
            &t,
            TextGesture::Move,
            (0.2, 0.8),
            (0.495, 0.505),
            16.0 / 9.0,
        );
        let (dx, dy, g) = snap(&m, (1_000, 300), &[]);
        assert_eq!((m.x + dx, m.y + dy), (5_000, 5_000));
        assert_eq!(
            g,
            Guides {
                x: Some(5_000),
                y: Some(5_000)
            }
        );
    }

    #[test]
    fn snapping_reaches_other_texts_and_the_safe_margin() {
        let mut t = text(0, 4);
        // Left edge near the 5 % margin: box half width 1 000 → centre 1 500.
        t.x = 1_560;
        t.y = 3_000;
        let (dx, _, g) = snap(&t, (1_000, 300), &[]);
        assert_eq!((t.x + dx, g.x), (1_500, Some(SAFE_MARGIN)));
        // Centre lines up with another text's centre.
        t.x = 7_050;
        t.y = 2_940;
        let (dx, dy, g) = snap(&t, (1_000, 300), &[(7_000, 3_000)]);
        assert_eq!((t.x + dx, t.y + dy), (7_000, 3_000));
        assert_eq!(
            g,
            Guides {
                x: Some(7_000),
                y: Some(3_000)
            }
        );
        // Bottom edge at the safe margin (half height 300 → centre 9 200).
        t.y = 9_150;
        let (_, dy, g) = snap(&t, (1_000, 300), &[]);
        assert_eq!((t.y + dy, g.y), (9_200, Some(FRAME_UNITS - SAFE_MARGIN)));
    }

    #[test]
    fn keyboard_moves_between_texts_in_time_order() {
        let texts = vec![text(5, 1), text(0, 1), text(2, 1)];
        assert_eq!(text_nav(&texts, None, true), Some(1));
        assert_eq!(text_nav(&texts, None, false), Some(0));
        assert_eq!(text_nav(&texts, Some(1), true), Some(2));
        assert_eq!(text_nav(&texts, Some(2), true), Some(0));
        assert_eq!(text_nav(&texts, Some(0), true), Some(0), "stays at the end");
        assert_eq!(
            text_nav(&texts, Some(1), false),
            Some(1),
            "stays at the start"
        );
        assert_eq!(text_nav(&[], None, true), None);
    }

    #[test]
    fn side_handle_changes_width_around_the_centre() {
        let t = text(0, 4); // width 8000, centred
        let (r, _) = apply_gesture(
            &t,
            TextGesture::Width { left: false },
            (0.9, 0.5),
            (0.8, 0.5),
            1.0,
        );
        assert_eq!((r.width, r.x), (6_000, t.x));
        let (l, _) = apply_gesture(
            &t,
            TextGesture::Width { left: true },
            (0.1, 0.5),
            (0.05, 0.5),
            1.0,
        );
        assert_eq!(l.width, 9_000);
        let (tiny, _) = apply_gesture(
            &t,
            TextGesture::Width { left: false },
            (0.9, 0.5),
            (0.0, 0.5),
            1.0,
        );
        assert_eq!(tiny.width, TextItem::MIN_WIDTH);
    }

    #[test]
    fn corner_handle_scales_size_and_width() {
        let t = text(0, 4); // size 600, width 8000, centre (0.5, 0.5)
        let (s, _) = apply_gesture(&t, TextGesture::Scale, (0.9, 0.5), (1.3, 0.5), 1.0);
        assert_eq!((s.style.points, s.width), (128, 16_000));
        let (small, _) = apply_gesture(
            &t,
            TextGesture::Scale,
            (0.9, 0.5),
            (0.5 + 0.4 / 100.0, 0.5),
            1.0,
        );
        assert_eq!(small.style.points, TextStyle::MIN_POINTS, "clamped");
        assert_eq!(small.width, TextItem::MIN_WIDTH.max(8_000 * 8 / 64));
    }

    #[test]
    fn lane_drag_moves_and_trims_with_a_minimum_length() {
        let t = text(2, 4);
        let s = Ticks::SECOND;
        let m = lane_drag(&t, LaneGesture::Move, s);
        assert_eq!((m.start, m.duration), (Ticks::from_seconds(3), t.duration));
        let m = lane_drag(&t, LaneGesture::Move, Ticks::from_seconds(-9));
        assert_eq!(m.start, Ticks::ZERO);
        let a = lane_drag(&t, LaneGesture::Start, s);
        assert_eq!((a.start, a.end()), (Ticks::from_seconds(3), t.end()));
        let a = lane_drag(&t, LaneGesture::Start, Ticks::from_seconds(9));
        assert_eq!(a.duration, TextItem::MIN_DURATION);
        let e = lane_drag(&t, LaneGesture::End, Ticks::ZERO - s);
        assert_eq!((e.start, e.duration), (t.start, Ticks::from_seconds(3)));
        let e = lane_drag(&t, LaneGesture::End, Ticks::from_seconds(-9));
        assert_eq!(e.duration, TextItem::MIN_DURATION);
    }

    #[test]
    fn font_search_puts_prefix_matches_first() {
        let families: Vec<String> = [
            "Arial",
            "Avenir",
            "Bebas Neue",
            "Helvetica Neue",
            "Neue Haas",
        ]
        .iter()
        .map(|s| (*s).to_owned())
        .collect();
        assert_eq!(font_matches(&families, ""), families);
        assert_eq!(
            font_matches(&families, " neue"),
            vec!["Neue Haas", "Bebas Neue", "Helvetica Neue"]
        );
        assert_eq!(font_matches(&families, "AV"), vec!["Avenir"]);
        assert!(font_matches(&families, "zzz").is_empty());
    }

    #[test]
    fn new_text_starts_at_the_playhead() {
        let end = Ticks::from_seconds(10);
        assert_eq!(
            new_text("Hi", Ticks::from_seconds(3), end, &[]).start,
            Ticks::from_seconds(3)
        );
        assert_eq!(new_text("Hi", end, end, &[]).start, Ticks::ZERO);
        assert_eq!(
            new_text("Hi", Ticks::ZERO, end, &[]).duration,
            NEW_TEXT_DURATION
        );
    }

    #[test]
    fn texts_moved_in_time_lose_their_anchor_and_restyled_ones_keep_it() {
        use clipforge_core::{ClipId, Command, TextAnchor};
        let mut t = TextItem::new("a", Ticks::SECOND, Ticks::SECOND);
        t.anchor = Some(TextAnchor {
            clip: ClipId::new(),
            offset: Ticks::ZERO,
        });
        let texts = vec![t.clone()];
        let mut moved = t.clone();
        moved.start = Ticks::from_seconds(2);
        let mut restyled = t.clone();
        restyled.style.bold = true;
        let out = reanchor_moved(
            &texts,
            Command::Batch {
                commands: vec![
                    Command::SetTexts {
                        entries: vec![(0, moved)],
                    },
                    Command::SetTexts {
                        entries: vec![(0, restyled)],
                    },
                ],
            },
        );
        let Command::Batch { commands } = out else {
            panic!()
        };
        let anchor = |c: &Command| match c {
            Command::SetTexts { entries } => entries[0].1.anchor,
            _ => panic!(),
        };
        assert_eq!(anchor(&commands[0]), None, "moved: anchored anew");
        assert_eq!(anchor(&commands[1]), t.anchor, "restyled: kept");
    }

    #[test]
    fn texts_moved_in_time_keep_their_lane_or_take_a_free_one() {
        let a = TextItem::new("a", Ticks::ZERO, Ticks::SECOND);
        let b = TextItem::new("b", Ticks::from_seconds(3), Ticks::SECOND);
        let texts = vec![a, b];
        // b onto a's time: its lane is taken, it moves down one.
        let out = moved_in_time(&texts, &[1], Ticks::ZERO - Ticks::from_seconds(3));
        assert_eq!((out[0].1.start, out[0].1.lane), (Ticks::ZERO, 1));
        // Into free time: the lane stays; never before 0.
        let out = moved_in_time(&texts, &[0], Ticks::from_seconds(10));
        assert_eq!(out[0].1.lane, 0);
        let out = moved_in_time(&texts, &[1], Ticks::ZERO - Ticks::from_seconds(99));
        assert_eq!(out[0].1.start, Ticks::ZERO);
    }

    #[test]
    fn a_shift_click_range_follows_time_order() {
        let texts: Vec<TextItem> = [4, 0, 2, 6]
            .iter()
            .map(|s| TextItem::new("t", Ticks::from_seconds(*s), Ticks::SECOND))
            .collect();
        // From the text at 0 s (index 1) to the one at 4 s (index 0).
        assert_eq!(time_range(&texts, 1, 0), vec![1, 2, 0]);
        assert_eq!(time_range(&texts, 3, 3), vec![3]);
        assert!(time_range(&texts, 9, 0).is_empty());
    }
}
