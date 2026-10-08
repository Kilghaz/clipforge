//! Drag state of the text lane, keyed by `TextId` so that a text removed
//! during a drag (undo, delete) cannot make a release hit another text.

use clipforge_core::Ticks;
use clipforge_core::text::{MAX_LANES, TextId, TextItem};

use super::{LaneGesture, clamp_lane_drag, lane_drag, shift_lanes};

/// The lane under the pointer from its row position (pointer y relative to
/// the top of the lane area, divided by the row height): `floor`, at least 0.
#[must_use]
pub(crate) fn lane_from_row(row: f32) -> i32 {
    if row.is_nan() || row < 0.0 {
        return 0;
    }
    // Truncation is the floor for a non-negative row; the cast saturates.
    #[allow(clippy::cast_possible_truncation)]
    let lane = row.floor() as i32;
    lane
}

/// Highest lane a vertical body drag may reach: one below the highest lane
/// used by texts that are not dragged; 0 when every text is dragged. At most
/// `MAX_LANES - 1`.
#[must_use]
pub(crate) fn reach_limit(texts: &[TextItem], dragged: &[TextId]) -> u8 {
    texts
        .iter()
        .filter(|t| !dragged.contains(&t.id))
        .map(|t| t.lane)
        .max()
        .map_or(0, |l| l.saturating_add(1))
        .min(MAX_LANES - 1)
}

/// Positions of the ids that still exist, with their texts, ascending by position.
#[must_use]
pub(crate) fn resolve_ids(texts: &[TextItem], ids: &[TextId]) -> Vec<(usize, TextItem)> {
    texts
        .iter()
        .enumerate()
        .filter(|(_, t)| ids.contains(&t.id))
        .map(|(i, t)| (i, t.clone()))
        .collect()
}

/// `texts` with every text of `current` put in by id (ids not found are ignored).
#[must_use]
pub(crate) fn overlay_by_id(texts: &[TextItem], current: &[TextItem]) -> Vec<TextItem> {
    texts
        .iter()
        .map(|t| current.iter().find(|c| c.id == t.id).unwrap_or(t).clone())
        .collect()
}

/// What a release commits: `(position now, current text)` for every current
/// text whose id still exists and that differs from its original (matched by
/// id); ascending by position. Empty when nothing changed or all are gone.
#[must_use]
pub(crate) fn changes_by_id(
    texts: &[TextItem],
    originals: &[TextItem],
    current: &[TextItem],
) -> Vec<(usize, TextItem)> {
    texts
        .iter()
        .enumerate()
        .filter_map(|(i, t)| {
            let cur = current.iter().find(|c| c.id == t.id)?;
            let orig = originals.iter().find(|o| o.id == t.id)?;
            (cur != orig).then(|| (i, cur.clone()))
        })
        .collect()
}

/// A drag on the text lane, keyed by `TextId`.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct LaneDrag {
    pub gesture: LaneGesture,
    /// Strip x (px) and lane at the press.
    pub press_x: f32,
    pub press_lane: i32,
    /// The dragged texts as they were, ascending by their position at the press.
    pub originals: Vec<TextItem>,
    /// The same texts (same order and ids) as shown now.
    pub current: Vec<TextItem>,
    /// The pointer moved past `editor_view::DRAG_THRESHOLD` or changed lane.
    pub live: bool,
    /// A Cmd/Ctrl press on an already selected text: it stays selected for
    /// the drag and leaves the selection on release if nothing moved.
    pub deselect_on_release: Option<TextId>,
}

/// A Cmd/Ctrl press on a text (Finder behaviour). An unselected text joins
/// the selection. A selected one stays in it, so the press can start a drag;
/// its id is returned and the caller drops it on release if the drag never
/// went live.
pub(crate) fn toggle_press(selection: &mut Vec<TextId>, id: TextId) -> Option<TextId> {
    if selection.contains(&id) {
        Some(id)
    } else {
        selection.push(id);
        None
    }
}

impl LaneDrag {
    /// Starts a drag of the texts with these ids (those that exist).
    pub(crate) fn new(
        texts: &[TextItem],
        ids: &[TextId],
        gesture: LaneGesture,
        press_x: f32,
        press_lane: i32,
    ) -> LaneDrag {
        let originals: Vec<TextItem> = resolve_ids(texts, ids)
            .into_iter()
            .map(|(_, t)| t)
            .collect();
        LaneDrag {
            gesture,
            press_x,
            press_lane,
            current: originals.clone(),
            originals,
            live: false,
            deselect_on_release: None,
        }
    }

    /// The text to take out of the selection on release: only when the press
    /// asked for it and the pointer never dragged.
    #[must_use]
    pub(crate) fn release_deselects(&self) -> Option<TextId> {
        self.deselect_on_release.filter(|_| !self.live)
    }

    pub(crate) fn ids(&self) -> Vec<TextId> {
        self.originals.iter().map(|t| t.id).collect()
    }

    /// One pointer move. `dt` is the time delta already decided by the caller.
    /// Clamped against the texts that are not dragged; `Move` changes lanes by `pointer_lane - press_lane`,
    /// limited by `reach_limit`; texts that no longer exist are dropped.
    pub(crate) fn step(&mut self, texts: &[TextItem], dt: Ticks, pointer_lane: i32) {
        let found = resolve_ids(texts, &self.ids());
        self.originals
            .retain(|o| found.iter().any(|(_, t)| t.id == o.id));
        let pairs: Vec<(usize, TextItem)> = self
            .originals
            .iter()
            .filter_map(|o| {
                let (i, _) = found.iter().find(|(_, t)| t.id == o.id)?;
                Some((*i, o.clone()))
            })
            .collect();
        let dt = clamp_lane_drag(texts, &pairs, self.gesture, dt);
        let mut moved: Vec<TextItem> = self
            .originals
            .iter()
            .map(|o| lane_drag(o, self.gesture, dt))
            .collect();
        let mut lanes_changed = false;
        if self.gesture == LaneGesture::Move && pointer_lane != self.press_lane {
            let mut delta = pointer_lane - self.press_lane;
            if delta > 0 {
                let top = self.originals.iter().map(|o| i32::from(o.lane)).max();
                let limit = i32::from(reach_limit(texts, &self.ids()));
                delta = delta.min((limit - top.unwrap_or(0)).max(0));
            }
            if delta != 0 {
                let moved_pairs: Vec<(usize, TextItem)> = pairs
                    .iter()
                    .zip(&moved)
                    .map(|((i, _), m)| (*i, m.clone()))
                    .collect();
                if let Some(lanes) = shift_lanes(texts, &moved_pairs, delta) {
                    for (m, lane) in moved.iter_mut().zip(lanes) {
                        m.lane = lane;
                    }
                    lanes_changed = true;
                }
            }
        }
        self.live = self.live || dt != Ticks::ZERO || lanes_changed;
        self.current = moved;
    }

    /// Rows the lane shows during the drag: 1 + the highest lane among the
    /// texts that are not dragged, the dragged originals and `current`; >= 1.
    #[must_use]
    pub(crate) fn rows(&self, texts: &[TextItem]) -> usize {
        let ids = self.ids();
        let top = texts
            .iter()
            .filter(|t| !ids.contains(&t.id))
            .chain(&self.originals)
            .chain(&self.current)
            .map(|t| t.lane)
            .max()
            .unwrap_or(0);
        usize::from(top) + 1
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn in_lane(start: i64, secs: i64, lane: u8) -> TextItem {
        let mut t = TextItem::new("t", Ticks::from_seconds(start), Ticks::from_seconds(secs));
        t.lane = lane;
        t
    }

    #[test]
    fn lane_from_row_floors_and_stays_at_zero_above_the_area() {
        assert_eq!(lane_from_row(-0.5), 0);
        assert_eq!(lane_from_row(0.0), 0);
        assert_eq!(lane_from_row(0.99), 0);
        assert_eq!(lane_from_row(1.0), 1);
        assert_eq!(lane_from_row(2.7), 2);
    }

    #[test]
    fn a_cmd_press_on_a_selected_text_keeps_it_and_the_drag_moves_it() {
        use crate::text_view::snap_lane_dt;
        use clipforge_core::FrameRate;
        let texts = vec![in_lane(1, 2, 0)];
        let id = texts[0].id;
        let mut selection = vec![id];
        let pending = toggle_press(&mut selection, id);
        assert_eq!(selection, vec![id], "still selected for the drag");
        let mut d = LaneDrag::new(&texts, &selection, LaneGesture::Move, 0.0, 0);
        d.deselect_on_release = pending;
        // Snapping inverted to off: the delta is the raw one in whole frames.
        let raw = Ticks::from_seconds(2);
        let s = snap_lane_dt(
            &d.originals,
            LaneGesture::Move,
            raw,
            &[],
            40.0,
            FrameRate::FPS_25,
            false,
        );
        d.step(&texts, s.dt, 0);
        assert!(d.live);
        assert_eq!(d.current[0].start, Ticks::from_seconds(3));
        assert_eq!(d.release_deselects(), None, "a drag keeps the selection");
    }

    #[test]
    fn a_cmd_click_without_movement_deselects_on_release() {
        let texts = vec![in_lane(1, 2, 0), in_lane(5, 2, 0)];
        let id = texts[0].id;
        let mut selection = vec![id, texts[1].id];
        let pending = toggle_press(&mut selection, id);
        let mut d = LaneDrag::new(&texts, &selection, LaneGesture::Move, 0.0, 0);
        d.deselect_on_release = pending;
        assert_eq!(d.release_deselects(), Some(id));
        // An unselected text just joins the selection, nothing to undo later.
        let mut sel = vec![id];
        assert_eq!(toggle_press(&mut sel, texts[1].id), None);
        assert_eq!(sel.len(), 2);
    }

    #[test]
    fn reach_limit_is_one_below_the_others() {
        let t = vec![in_lane(0, 1, 0), in_lane(2, 1, 2), in_lane(5, 1, 3)];
        assert_eq!(reach_limit(&t, &[t[2].id]), 3);
        assert_eq!(reach_limit(&t, &[t[0].id, t[1].id, t[2].id]), 0);
        let t = vec![in_lane(0, 1, 7), in_lane(2, 1, 0)];
        assert_eq!(reach_limit(&t, &[t[1].id]), 7);
    }

    #[test]
    fn a_single_text_dragged_down_and_back_shows_at_most_two_rows() {
        let texts = vec![in_lane(0, 2, 0)];
        let mut d = LaneDrag::new(&texts, &[texts[0].id], LaneGesture::Move, 0.0, 0);
        for lane in [0, 1, 2, 3, 4, 3, 2, 1, 0] {
            d.step(&texts, Ticks::ZERO, lane);
            assert!(d.rows(&texts) <= 2, "rows at pointer lane {lane}");
            assert!(d.current.iter().all(|t| t.lane <= 1));
        }
        assert_eq!(d.current[0].lane, 0);
    }

    #[test]
    fn dragging_below_the_last_lane_adds_one_lane_only() {
        let texts = vec![in_lane(0, 2, 0), in_lane(5, 2, 1)];
        let mut d = LaneDrag::new(&texts, &[texts[0].id], LaneGesture::Move, 0.0, 0);
        for lane in [1, 2, 3, 5] {
            d.step(&texts, Ticks::ZERO, lane);
            assert!(d.current[0].lane <= 2);
            assert!(d.rows(&texts) <= 3);
        }
        assert_eq!(d.current[0].lane, 2);
    }

    #[test]
    fn a_group_keeps_its_lane_spacing_and_stops_at_the_reach() {
        let texts = vec![in_lane(0, 2, 0), in_lane(3, 2, 1), in_lane(6, 2, 0)];
        let ids = [texts[0].id, texts[1].id];
        let mut d = LaneDrag::new(&texts, &ids, LaneGesture::Move, 0.0, 0);
        d.step(&texts, Ticks::ZERO, 4);
        let lanes: Vec<u8> = d.current.iter().map(|t| t.lane).collect();
        assert_eq!(lanes, vec![0, 1]);
        assert!(d.current.iter().all(|t| t.lane <= 1));
    }

    #[test]
    fn a_group_moves_down_while_it_stays_within_the_reach() {
        let texts = vec![in_lane(0, 2, 0), in_lane(3, 2, 1), in_lane(6, 2, 2)];
        let ids = [texts[0].id, texts[1].id];
        let mut d = LaneDrag::new(&texts, &ids, LaneGesture::Move, 0.0, 0);
        d.step(&texts, Ticks::ZERO, 4);
        let lanes: Vec<u8> = d.current.iter().map(|t| t.lane).collect();
        assert_eq!(lanes, vec![2, 3]);
    }

    #[test]
    fn trims_never_change_lanes() {
        let s = Ticks::from_seconds;
        let texts = vec![in_lane(2, 4, 1)];
        for g in [LaneGesture::Start, LaneGesture::End] {
            let mut d = LaneDrag::new(&texts, &[texts[0].id], g, 0.0, 1);
            d.step(&texts, s(1), 5);
            assert_eq!(d.current[0].lane, 1);
            match g {
                LaneGesture::Start => assert_eq!(d.current[0].start, s(3)),
                _ => assert_eq!(d.current[0].duration, s(5)),
            }
        }
    }

    #[test]
    fn a_removed_text_drops_out_and_release_changes_nothing() {
        let texts = vec![in_lane(0, 2, 0), in_lane(5, 2, 0)];
        let x = texts[0].id;
        let mut d = LaneDrag::new(&texts, &[x], LaneGesture::Move, 0.0, 0);
        d.step(&texts, Ticks::from_seconds(1), 0);
        let after = vec![texts[1].clone()];
        d.step(&after, Ticks::from_seconds(1), 0);
        assert!(d.current.is_empty() && d.originals.is_empty());
        assert!(changes_by_id(&after, &d.originals, &d.current).is_empty());
    }

    #[test]
    fn changes_by_id_finds_texts_after_their_positions_moved() {
        let texts = [
            in_lane(0, 1, 0),
            in_lane(2, 1, 0),
            in_lane(4, 1, 0),
            in_lane(6, 1, 0),
        ];
        let originals = vec![texts[2].clone(), texts[3].clone()];
        let current: Vec<TextItem> = originals
            .iter()
            .map(|o| lane_drag(o, LaneGesture::Move, Ticks::from_seconds(1)))
            .collect();
        let now = vec![texts[1].clone(), texts[2].clone(), texts[3].clone()];
        let ch = changes_by_id(&now, &originals, &current);
        assert_eq!(ch.len(), 2);
        assert_eq!((ch[0].0, &ch[0].1), (1, &current[0]));
        assert_eq!((ch[1].0, &ch[1].1), (2, &current[1]));
        assert!(changes_by_id(&now, &originals, &originals).is_empty());
    }

    #[test]
    fn overlay_by_id_replaces_only_matching_texts() {
        let texts = vec![in_lane(0, 1, 0), in_lane(2, 1, 0)];
        let mut moved = texts[1].clone();
        moved.lane = 3;
        let stranger = in_lane(9, 1, 5);
        let out = overlay_by_id(&texts, &[moved.clone(), stranger]);
        assert_eq!(out, vec![texts[0].clone(), moved]);
    }

    #[test]
    fn time_moves_stop_at_neighbours_in_the_lane() {
        let s = Ticks::from_seconds;
        let texts = vec![in_lane(0, 2, 0), in_lane(3, 2, 0), in_lane(8, 2, 0)];
        let mut d = LaneDrag::new(&texts, &[texts[1].id], LaneGesture::Move, 0.0, 0);
        d.step(&texts, s(10), 0);
        assert_eq!(d.current[0].start, s(6));
        d.step(&texts, s(-10), 0);
        assert_eq!(d.current[0].start, s(2));
    }
}
