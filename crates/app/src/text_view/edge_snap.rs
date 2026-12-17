//! Edge snapping for the text lane: a drag or trim lines a text edge up
//! with a clip edge when it is within `SNAP_PX` on screen, else it moves in
//! whole frames. Pure.

use clipforge_core::text::TextItem;
use clipforge_core::timeline::placements;
use clipforge_core::{Clip, FrameRate, Ticks};

use super::LaneGesture;
use crate::editor_view::whole_frames;

/// Snap distance on screen, logical px (same at every zoom).
pub(crate) const SNAP_PX: f32 = 8.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct EdgeSnap {
    /// Time delta to apply.
    pub dt: Ticks,
    /// The clip edge the delta lines up with, when it snapped.
    pub edge: Option<Ticks>,
}

/// Start and end of every clip, sorted ascending, duplicates removed.
#[must_use]
pub(crate) fn clip_edges(clips: &[Clip]) -> Vec<Ticks> {
    let mut edges: Vec<Ticks> = placements(clips)
        .iter()
        .flat_map(|p| [p.start, p.end])
        .collect();
    edges.sort();
    edges.dedup();
    edges
}

/// Candidate text edges per gesture.
fn candidates(items: &[TextItem], gesture: LaneGesture) -> Vec<Ticks> {
    items
        .iter()
        .flat_map(|t| match gesture {
            LaneGesture::Move => vec![t.start, t.end()],
            LaneGesture::Start => vec![t.start],
            LaneGesture::End => vec![t.end()],
        })
        .collect()
}

/// The time delta of a lane drag: with `snap` the nearest clip edge within
/// `SNAP_PX` pixels (for any candidate edge of the dragged texts), else the
/// raw delta in whole frames.
#[must_use]
pub(crate) fn snap_lane_dt(
    originals: &[TextItem],
    gesture: LaneGesture,
    raw_dt: Ticks,
    edges: &[Ticks],
    pps: f32,
    rate: FrameRate,
    snap: bool,
) -> EdgeSnap {
    snap_dt(
        &candidates(originals, gesture),
        raw_dt,
        edges,
        pps,
        rate,
        snap,
    )
}

/// The time delta of any timeline drag (texts, songs): with `snap` the
/// nearest target within `SNAP_PX` pixels for any of the dragged edges
/// `cands`, else the raw delta in whole frames.
#[must_use]
pub(crate) fn snap_dt(
    cands: &[Ticks],
    raw_dt: Ticks,
    targets: &[Ticks],
    pps: f32,
    rate: FrameRate,
    snap: bool,
) -> EdgeSnap {
    if snap && pps > 0.0 {
        let reach = Ticks::from_seconds_f64(f64::from(SNAP_PX) / f64::from(pps)).flicks();
        let mut cands = cands.to_vec();
        cands.sort();
        cands.dedup();
        let mut sorted: Vec<Ticks> = targets.to_vec();
        sorted.sort();
        let mut best: Option<(i64, Ticks, Ticks)> = None;
        for &edge in &sorted {
            for &cand in &cands {
                let dt = edge - cand;
                let dist = (raw_dt.flicks() - dt.flicks()).abs();
                if dist <= reach && best.is_none_or(|(d, _, _)| dist < d) {
                    best = Some((dist, dt, edge));
                }
            }
        }
        if let Some((_, dt, edge)) = best {
            return EdgeSnap {
                dt,
                edge: Some(edge),
            };
        }
    }
    EdgeSnap {
        dt: whole_frames(raw_dt, rate),
        edge: None,
    }
}

/// Whether a guide shows: some candidate edge of `current` lies exactly on
/// `edge`.
#[must_use]
pub(crate) fn guide_holds(current: &[TextItem], gesture: LaneGesture, edge: Ticks) -> bool {
    candidates(current, gesture).contains(&edge)
}

#[cfg(test)]
mod tests {
    use super::*;
    use clipforge_core::MediaId;

    const RATE: FrameRate = FrameRate::FPS_25;

    fn s(n: i64) -> Ticks {
        Ticks::from_seconds(n)
    }
    fn ms(n: i64) -> Ticks {
        Ticks::from_seconds_f64(n as f64 / 1000.0)
    }
    fn text(start: Ticks, dur: Ticks) -> TextItem {
        TextItem::new("A", start, dur)
    }
    fn edges() -> Vec<Ticks> {
        vec![s(0), s(4), s(8)]
    }

    #[test]
    fn clip_edges_are_every_start_and_end_once() {
        let clips: Vec<Clip> = (0..3).map(|_| Clip::photo(MediaId::new(), s(4))).collect();
        assert_eq!(clip_edges(&clips), vec![s(0), s(4), s(8), s(12)]);
    }

    #[test]
    fn a_moved_text_snaps_its_start_to_a_near_clip_edge() {
        let t = [text(s(1), s(2))];
        let r = snap_lane_dt(&t, LaneGesture::Move, ms(2900), &edges(), 40.0, RATE, true);
        assert_eq!(r.dt, s(3));
        assert_eq!(r.edge, Some(s(4)));
    }

    #[test]
    fn a_moved_text_snaps_its_end_too() {
        // end 3 s; raw +4.95 -> end 7.95, start 5.95; edge 8 is 0.05 away.
        let t = [text(s(1), s(2))];
        let r = snap_lane_dt(&t, LaneGesture::Move, ms(4950), &edges(), 40.0, RATE, true);
        assert_eq!(r.dt, s(5));
        assert_eq!(r.edge, Some(s(8)));
    }

    #[test]
    fn a_trimmed_start_snaps_and_only_start_candidates_count() {
        let t = [text(s(1), s(2))];
        let r = snap_lane_dt(&t, LaneGesture::Start, ms(2900), &edges(), 40.0, RATE, true);
        assert_eq!((r.dt, r.edge), (s(3), Some(s(4))));
        // Raw +1.05 s: the start would land at 2.05 s, out of reach of edge 4.
        // The end would land at 4.05 s, near edge 4, but must not count.
        let r = snap_lane_dt(&t, LaneGesture::Start, ms(1050), &edges(), 40.0, RATE, true);
        assert_eq!(r.edge, None, "the end at 3 s must not count");
    }

    #[test]
    fn a_trimmed_end_snaps() {
        let t = [text(s(1), s(2))];
        let r = snap_lane_dt(&t, LaneGesture::End, ms(1050), &edges(), 40.0, RATE, true);
        assert_eq!((r.dt, r.edge), (s(1), Some(s(4))));
        let r = snap_lane_dt(&t, LaneGesture::End, ms(-950), &edges(), 40.0, RATE, true);
        assert_eq!(r.edge, None, "the start at 1 s must not count");
    }

    #[test]
    fn a_group_snaps_on_the_nearest_edge_of_any_text_and_keeps_spacing() {
        let t = [text(s(1), s(1)), text(s(5), s(2))];
        // second end 7 + 0.95 = 7.95 -> edge 8; dt = 1 s for both.
        let r = snap_lane_dt(&t, LaneGesture::Move, ms(950), &edges(), 40.0, RATE, true);
        assert_eq!((r.dt, r.edge), (s(1), Some(s(8))));
    }

    #[test]
    fn the_snap_distance_is_eight_pixels_at_any_zoom() {
        let t = [text(s(1), s(2))];
        let e = [s(4)];
        let go = |raw, pps| snap_lane_dt(&t, LaneGesture::Start, raw, &e, pps, RATE, true).edge;
        assert!(go(ms(2810), 40.0).is_some());
        assert!(go(ms(2790), 40.0).is_none());
        assert!(go(ms(3000 - 1900), 4.0).is_some());
        assert!(go(ms(3000 - 2100), 4.0).is_none());
    }

    #[test]
    fn far_zoomed_out_the_nearest_edge_wins() {
        // pps 0.5 -> reach 16 s. Start candidate 1 s, edges 4 and 8.
        let t = [text(s(1), s(2))];
        let r = snap_lane_dt(&t, LaneGesture::Start, s(6), &edges(), 0.5, RATE, true);
        assert_eq!(r.edge, Some(s(8)));
        let r = snap_lane_dt(&t, LaneGesture::Start, s(4), &edges(), 0.5, RATE, true);
        assert_eq!(r.edge, Some(s(4)));
    }

    #[test]
    fn without_snapping_the_delta_is_whole_frames() {
        let t = [text(s(1), s(2))];
        let raw = ms(2905);
        let off = snap_lane_dt(&t, LaneGesture::Move, raw, &edges(), 40.0, RATE, false);
        assert_eq!(off.dt, whole_frames(raw, RATE));
        assert_eq!(off.edge, None);
        let far = snap_lane_dt(&t, LaneGesture::Move, s(20), &edges(), 40.0, RATE, true);
        assert_eq!((far.dt, far.edge), (s(20), None));
    }

    #[test]
    fn guide_holds_only_when_an_edge_lies_on_it() {
        let moved = [text(ms(3900), s(2))];
        assert!(!guide_holds(&moved, LaneGesture::Move, s(4)));
        let on = [text(s(4), s(2))];
        assert!(guide_holds(&on, LaneGesture::Move, s(4)));
        let end_on = [text(s(2), s(2))];
        assert!(!guide_holds(&end_on, LaneGesture::Start, s(4)));
        assert!(guide_holds(&end_on, LaneGesture::End, s(4)));
    }

    #[test]
    fn a_zero_scale_falls_back_to_whole_frames() {
        let t = [text(s(1), s(2))];
        let raw = ms(2905);
        let r = snap_lane_dt(&t, LaneGesture::Move, raw, &edges(), 0.0, RATE, true);
        assert_eq!(r.dt, whole_frames(raw, RATE));
        assert_eq!(r.edge, None);
    }

    #[test]
    fn a_snapped_move_then_clamped_by_a_neighbour_shows_no_guide() {
        // The dragged text (1..3 s) snaps its start to edge 4, but a
        // neighbour at 3.5 s on the same lane stops it first.
        let mut a = text(s(1), s(2));
        let mut n = text(ms(3500), s(2));
        a.lane = 0;
        n.lane = 0;
        let texts = vec![a.clone(), n];
        let mut drag = crate::text_view::LaneDrag::new(&texts, &[a.id], LaneGesture::Move, 0.0, 0);
        let r = snap_lane_dt(
            &drag.originals,
            LaneGesture::Move,
            ms(2900),
            &edges(),
            40.0,
            RATE,
            true,
        );
        assert_eq!(r.edge, Some(s(4)));
        drag.step(&texts, r.dt, 0);
        assert!(!guide_holds(&drag.current, LaneGesture::Move, s(4)));
    }
}
