//! Transform editing maths for the monitor transform mode (#27): where the
//! handles are, which one the pointer hits, the transform after a drag
//! (with snapping) and arrow-key nudges. Pure view-model logic, no Slint.
//!
//! Coordinates are fractions of the frame (x across, y down). Distances and
//! angles are measured in a frame of `(aspect, 1)` units so they are true on
//! screen; results are converted back at the edges of the API.

use clipforge_core::transform::Area;
use clipforge_core::{CropArea, Fit, Transform};
use clipforge_render::{NO_CAMERA, frame_placement};

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum Handle {
    /// Inside the picture: move.
    Body,
    /// Corner 0..4: top-left, top-right, bottom-right, bottom-left. Zoom, aspect kept.
    Corner(u8),
    /// Edge 0..4: top, right, bottom, left. Crop that edge.
    Edge(u8),
    /// The knob above the top edge: turn.
    Rotate,
}

/// What the overlay draws (mirrors the Slint `TransformView`).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct TransformGeometry {
    pub corners: [(f64, f64); 4],
    /// Edge midpoints: top, right, bottom, left.
    pub edges: [(f64, f64); 4],
    /// Rotate handle, `KNOB_DISTANCE` above the top edge midpoint, turned with the picture.
    pub knob: (f64, f64),
    pub centre: (f64, f64),
    /// Free angle only (quarter turns are in the picture).
    pub angle_degrees: f64,
}

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Snapped {
    pub x: bool,
    pub y: bool,
    pub angle: bool,
}

pub(crate) const SNAP_DISTANCE: f64 = 0.012;
pub(crate) const SNAP_ANGLE: f64 = 3.0;
pub(crate) const KNOB_DISTANCE: f64 = 0.06;
const NUDGE: i32 = 50;
const NUDGE_BIG: i32 = 500;
const ONE: f64 = 10_000.0;

type P = (f64, f64);

fn to_a(p: P, aspect: f64) -> P {
    (p.0 * aspect, p.1)
}

fn from_a(p: P, aspect: f64) -> P {
    (p.0 / aspect, p.1)
}

fn dist(a: P, b: P) -> f64 {
    (a.0 - b.0).hypot(a.1 - b.1)
}

fn area_to_a(a: Area, aspect: f64) -> Area {
    Area {
        x: a.x * aspect,
        y: a.y,
        width: a.width * aspect,
        height: a.height,
    }
}

/// The fit's picture box for a clip as fractions of the frame; `picture` is
/// the shown size (after quarter turns).
pub(crate) fn base_area(
    picture: (u32, u32),
    aspect: f64,
    fit: Fit,
    area: Option<CropArea>,
) -> Area {
    const H: u32 = 1080;
    let whole = Area {
        x: 0.0,
        y: 0.0,
        width: 1.0,
        height: 1.0,
    };
    if !(aspect.is_finite() && aspect > 0.0) {
        return whole;
    }
    let w = (f64::from(H) * aspect).round().clamp(1.0, 100_000.0);
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let wi = w as u32;
    let target = Area {
        x: 0.0,
        y: 0.0,
        width: f64::from(wi),
        height: f64::from(H),
    };
    match frame_placement(picture, target, fit, area, &Transform::IDENTITY, NO_CAMERA) {
        Some(p) => Area {
            x: p.dst.x / w,
            y: p.dst.y / f64::from(H),
            width: p.dst.width / w,
            height: p.dst.height / f64::from(H),
        },
        None => whole,
    }
}

/// A point given as fractions of the frame, as fractions of `cell` (itself
/// fractions of the frame).
pub(crate) fn to_cell(cell: Area, p: P) -> P {
    ((p.0 - cell.x) / cell.width, (p.1 - cell.y) / cell.height)
}

/// The inverse of [`to_cell`].
pub(crate) fn to_frame(cell: Area, p: P) -> P {
    (cell.x + p.0 * cell.width, cell.y + p.1 * cell.height)
}

/// A hit tolerance given as a fraction of the frame height, as a fraction of
/// the height of `cell` (the transform maths run in cell fractions).
pub(crate) fn cell_tolerance(cell: Area, tolerance: f64) -> f64 {
    tolerance / cell.height
}

/// Corners and the unit "up" vector of the visible part, in `(aspect, 1)` space.
fn corners_a(t: Transform, base: Area, aspect: f64) -> [P; 4] {
    t.place(area_to_a(base, aspect), (aspect, 1.0)).corners()
}

fn centre_of(c: &[P; 4]) -> P {
    ((c[0].0 + c[2].0) / 2.0, (c[0].1 + c[2].1) / 2.0)
}

fn mid(a: P, b: P) -> P {
    ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0)
}

pub(crate) fn geometry(t: Transform, base: Area, aspect: f64) -> TransformGeometry {
    let aspect = if aspect.is_finite() && aspect > 0.0 {
        aspect
    } else {
        1.0
    };
    let c = corners_a(t, base, aspect);
    let top = mid(c[0], c[1]);
    let (ux, uy) = (c[0].0 - c[3].0, c[0].1 - c[3].1);
    let len = ux.hypot(uy);
    let knob = if len > 1e-12 {
        (
            top.0 + ux / len * KNOB_DISTANCE,
            top.1 + uy / len * KNOB_DISTANCE,
        )
    } else {
        (top.0, top.1 - KNOB_DISTANCE)
    };
    let back = |p: P| from_a(p, aspect);
    TransformGeometry {
        corners: c.map(back),
        edges: [
            mid(c[0], c[1]),
            mid(c[1], c[2]),
            mid(c[2], c[3]),
            mid(c[3], c[0]),
        ]
        .map(back),
        knob: back(knob),
        centre: back(centre_of(&c)),
        angle_degrees: f64::from(t.angle) / 100.0,
    }
}

/// Handle under the pointer; `tolerance` in frame-height fractions. Handles
/// win over `Body`.
pub(crate) fn hit(
    g: &TransformGeometry,
    p: (f64, f64),
    aspect: f64,
    tolerance: f64,
) -> Option<Handle> {
    if !(aspect.is_finite() && aspect > 0.0 && p.0.is_finite() && p.1.is_finite()) {
        return None;
    }
    let p = to_a(p, aspect);
    let d_to = |q: P| dist(p, to_a(q, aspect));
    if d_to(g.knob) <= tolerance {
        return Some(Handle::Rotate);
    }
    let nearest = |pts: &[P; 4]| {
        pts.iter()
            .enumerate()
            .map(|(i, &q)| (i, d_to(q)))
            .filter(|&(_, d)| d <= tolerance)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(i, _)| i as u8)
    };
    if let Some(i) = nearest(&g.corners) {
        return Some(Handle::Corner(i));
    }
    if let Some(i) = nearest(&g.edges) {
        return Some(Handle::Edge(i));
    }
    let c = g.corners.map(|q| to_a(q, aspect));
    let (u, v) = (
        (c[1].0 - c[0].0, c[1].1 - c[0].1),
        (c[3].0 - c[0].0, c[3].1 - c[0].1),
    );
    let d = (p.0 - c[0].0, p.1 - c[0].1);
    let (uu, vv) = (u.0 * u.0 + u.1 * u.1, v.0 * v.0 + v.1 * v.1);
    if uu <= 0.0 || vv <= 0.0 {
        return None;
    }
    let (a, b) = ((d.0 * u.0 + d.1 * u.1) / uu, (d.0 * v.0 + d.1 * v.1) / vv);
    ((0.0..=1.0).contains(&a) && (0.0..=1.0).contains(&b)).then_some(Handle::Body)
}

fn round_i32(v: f64) -> i32 {
    #[allow(clippy::cast_possible_truncation)]
    {
        v.round().clamp(-1.0e9, 1.0e9) as i32
    }
}

/// Smallest shift (within `SNAP_DISTANCE`) that brings one of `(value, target)`
/// pairs together, with the index of the winning pair.
fn best_shift(pairs: &[(f64, f64)]) -> Option<(usize, f64)> {
    pairs
        .iter()
        .map(|&(v, target)| target - v)
        .enumerate()
        .filter(|(_, s)| s.abs() <= SNAP_DISTANCE)
        .min_by(|a, b| a.1.abs().total_cmp(&b.1.abs()))
}

/// Moves the offset so the visible part's centre is where it was at `start`.
fn keep_visible_centre(t: Transform, start_centre: P, base: Area, aspect: f64) -> Transform {
    let t = t.clamped();
    let new_centre = centre_of(&corners_a(t, base, aspect));
    Transform {
        x: t.x
            .saturating_add(round_i32((start_centre.0 - new_centre.0) / aspect * ONE)),
        y: t.y
            .saturating_add(round_i32((start_centre.1 - new_centre.1) * ONE)),
        ..t
    }
}

/// The transform after dragging `handle` from `from` to `to`, starting from
/// `start`. `snap`: false while Cmd/Ctrl is held.
pub(crate) fn drag(
    start: Transform,
    handle: Handle,
    from: (f64, f64),
    to: (f64, f64),
    base: Area,
    aspect: f64,
    snap: bool,
) -> (Transform, Snapped) {
    let finite = |p: (f64, f64)| p.0.is_finite() && p.1.is_finite();
    if !(aspect.is_finite() && aspect > 0.0 && finite(from) && finite(to)) {
        return (start.clamped(), Snapped::default());
    }
    let mut snapped = Snapped::default();
    let mut t = start;
    let (fa, ta) = (to_a(from, aspect), to_a(to, aspect));
    let corners = corners_a(start, base, aspect);
    let c = centre_of(&corners);
    match handle {
        Handle::Body => {
            t.x = start.x.saturating_add(round_i32((to.0 - from.0) * ONE));
            t.y = start.y.saturating_add(round_i32((to.1 - from.1) * ONE));
            if snap {
                let cs = corners_a(t.clamped(), base, aspect).map(|q| from_a(q, aspect));
                let centre = ((cs[0].0 + cs[2].0) / 2.0, (cs[0].1 + cs[2].1) / 2.0);
                let min_x = cs.iter().map(|q| q.0).fold(f64::INFINITY, f64::min);
                let max_x = cs.iter().map(|q| q.0).fold(f64::NEG_INFINITY, f64::max);
                let min_y = cs.iter().map(|q| q.1).fold(f64::INFINITY, f64::min);
                let max_y = cs.iter().map(|q| q.1).fold(f64::NEG_INFINITY, f64::max);
                // Only the centre pair lights the centre guide; edges snap silently.
                if let Some((i, s)) = best_shift(&[(centre.0, 0.5), (min_x, 0.0), (max_x, 1.0)]) {
                    t.x = t.x.saturating_add(round_i32(s * ONE));
                    snapped.x = i == 0;
                }
                if let Some((i, s)) = best_shift(&[(centre.1, 0.5), (min_y, 0.0), (max_y, 1.0)]) {
                    t.y = t.y.saturating_add(round_i32(s * ONE));
                    snapped.y = i == 0;
                }
            }
        }
        Handle::Corner(_) => {
            let (d0, d1) = (dist(fa, c), dist(ta, c));
            if d0 > 1e-9 {
                let z = f64::from(start.zoom) * d1 / d0;
                #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                {
                    t.zoom = z.round().clamp(0.0, f64::from(u32::MAX)) as u32;
                }
                t = keep_visible_centre(t, c, base, aspect);
            }
        }
        Handle::Edge(i) => {
            let i = usize::from(i % 4);
            let (sin, cos) = start.radians().sin_cos();
            let normal = [(0.0, -1.0), (1.0, 0.0), (0.0, 1.0), (-1.0, 0.0)][i];
            let n = (
                normal.0 * cos - normal.1 * sin,
                normal.0 * sin + normal.1 * cos,
            );
            let d = (ta.0 - fa.0) * n.0 + (ta.1 - fa.1) * n.1;
            let whole = if i % 2 == 0 {
                base.height * start.zoom_factor()
            } else {
                base.width * aspect * start.zoom_factor()
            };
            if whole > 1e-12 {
                let c = &mut t.crop;
                let (edge, opposite) = match i {
                    0 => (&mut c.top, c.bottom),
                    1 => (&mut c.right, c.left),
                    2 => (&mut c.bottom, c.top),
                    _ => (&mut c.left, c.right),
                };
                let room = Transform::CROP_MAX.saturating_sub(opposite);
                let new = (f64::from(*edge) - d / whole * ONE)
                    .round()
                    .clamp(0.0, f64::from(room));
                #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                {
                    *edge = new as u16;
                }
            }
        }
        Handle::Rotate => {
            let a0 = (fa.1 - c.1).atan2(fa.0 - c.0);
            let a1 = (ta.1 - c.1).atan2(ta.0 - c.0);
            let mut delta = (a1 - a0).to_degrees();
            if delta > 180.0 {
                delta -= 360.0;
            } else if delta < -180.0 {
                delta += 360.0;
            }
            let mut deg = f64::from(start.angle) / 100.0 + delta;
            if snap {
                for target in [-180.0, -90.0, 0.0, 90.0, 180.0] {
                    if (deg - target).abs() <= SNAP_ANGLE {
                        deg = target;
                        snapped.angle = true;
                    }
                }
            }
            t.angle = round_i32(deg * 100.0);
            t = keep_visible_centre(t, c, base, aspect);
        }
    }
    (t.clamped(), snapped)
}

/// Arrow-key nudge: dx, dy in {-1, 0, 1}.
pub(crate) fn nudge(t: Transform, dx: i32, dy: i32, big: bool) -> Transform {
    let step = if big { NUDGE_BIG } else { NUDGE };
    Transform {
        x: t.x.saturating_add(dx.saturating_mul(step)),
        y: t.y.saturating_add(dy.saturating_mul(step)),
        ..t
    }
    .clamped()
}

#[cfg(test)]
mod tests {
    use super::*;
    use clipforge_core::transform::Crop;
    use proptest::prelude::*;

    const ASPECT: f64 = 16.0 / 9.0;

    fn base() -> Area {
        base_area((1500, 1000), ASPECT, Fit::Contain, None)
    }

    #[test]
    fn frame_and_cell_fractions_round_trip() {
        let cell = Area {
            x: 0.5,
            y: 0.25,
            width: 0.5,
            height: 0.75,
        };
        for p in [(0.5, 0.25), (0.75, 0.5), (1.0, 1.0), (0.1, -0.2)] {
            assert!(close(to_frame(cell, to_cell(cell, p)), p));
        }
        assert!(close(to_cell(cell, (0.5, 0.25)), (0.0, 0.0)));
        assert!(close(to_cell(cell, (1.0, 1.0)), (1.0, 1.0)));
    }

    #[test]
    fn the_tolerance_grows_for_a_small_cell() {
        let cell = Area {
            x: 0.0,
            y: 0.0,
            width: 0.5,
            height: 0.5,
        };
        assert!((cell_tolerance(cell, 0.025) - 0.05).abs() < 1e-12);
    }

    fn close(a: (f64, f64), b: (f64, f64)) -> bool {
        (a.0 - b.0).abs() < 1e-6 && (a.1 - b.1).abs() < 1e-6
    }

    fn dist_a(a: (f64, f64), b: (f64, f64)) -> f64 {
        ((a.0 - b.0) * ASPECT).hypot(a.1 - b.1)
    }

    #[test]
    fn base_area_matches_the_renderer() {
        let c = base_area((1500, 1000), ASPECT, Fit::Contain, None);
        assert!((c.height - 1.0).abs() < 1e-3);
        assert!((c.x + c.width / 2.0 - 0.5).abs() < 1e-3);
        assert!(c.width < 1.0);
        let v = base_area((1500, 1000), ASPECT, Fit::Cover, None);
        assert!((v.width - 1.0).abs() < 1e-3);
        assert!(v.height > 1.0);
        // A free crop area filling the frame: the base is the frame itself.
        let area = CropArea {
            x: 1_000,
            y: 1_000,
            width: 4_000,
            height: 3_000,
        };
        let a = base_area((1500, 1000), ASPECT, Fit::Cover, Some(area));
        assert!(
            (a.width - 1.0).abs() < 1e-3 && (a.height - 1.0).abs() < 1e-3,
            "{a:?}"
        );
        // Inside: the area (3:2 here) fitted into the 16:9 frame.
        let a = base_area(
            (1500, 1000),
            ASPECT,
            Fit::Contain,
            Some(CropArea {
                x: 0,
                y: 0,
                width: 5_000,
                height: 5_000,
            }),
        );
        assert!((a.height - 1.0).abs() < 1e-3 && a.width < 1.0, "{a:?}");
        let empty = base_area((0, 0), ASPECT, Fit::Contain, None);
        assert_eq!(
            empty,
            Area {
                x: 0.0,
                y: 0.0,
                width: 1.0,
                height: 1.0
            }
        );
    }

    #[test]
    fn geometry_of_identity_is_the_base_box() {
        let b = base();
        let g = geometry(Transform::IDENTITY, b, ASPECT);
        assert!(close(g.corners[0], (b.x, b.y)));
        assert!(close(g.corners[2], (b.x + b.width, b.y + b.height)));
        assert!(close(g.edges[0], (b.x + b.width / 2.0, b.y)));
        assert!(close(g.edges[3], (b.x, b.y + b.height / 2.0)));
        assert!(close(g.centre, b.centre()));
        assert!(g.knob.1 < g.edges[0].1);
        assert!((dist_a(g.knob, g.edges[0]) - KNOB_DISTANCE).abs() < 1e-9);
        assert!((g.knob.0 - g.edges[0].0).abs() < 1e-9);
        assert_eq!(g.angle_degrees, 0.0);
    }

    #[test]
    fn hit_finds_corners_edges_knob_and_body() {
        let g = geometry(Transform::IDENTITY, base(), ASPECT);
        let tol = 0.01;
        assert_eq!(hit(&g, g.knob, ASPECT, tol), Some(Handle::Rotate));
        assert_eq!(hit(&g, g.corners[1], ASPECT, tol), Some(Handle::Corner(1)));
        assert_eq!(hit(&g, g.edges[3], ASPECT, tol), Some(Handle::Edge(3)));
        assert_eq!(hit(&g, g.centre, ASPECT, tol), Some(Handle::Body));
        assert_eq!(hit(&g, (0.0, 0.0), ASPECT, tol), None);
        let near_corner = (g.corners[0].0 + 0.002, g.corners[0].1 + 0.002);
        assert_eq!(hit(&g, near_corner, ASPECT, tol), Some(Handle::Corner(0)));
        let t = Transform {
            angle: 4_500,
            zoom: 5_000,
            ..Transform::IDENTITY
        };
        let g = geometry(t, base(), ASPECT);
        assert_eq!(hit(&g, g.centre, ASPECT, tol), Some(Handle::Body));
        assert_eq!(hit(&g, (0.0, 0.0), ASPECT, tol), None);
    }

    #[test]
    fn dragging_the_body_moves_the_picture() {
        let (t, s) = drag(
            Transform::IDENTITY,
            Handle::Body,
            (0.5, 0.5),
            (0.6, 0.45),
            base(),
            ASPECT,
            false,
        );
        assert_eq!((t.x, t.y), (1_000, -500));
        assert_eq!(s, Snapped::default());
    }

    #[test]
    fn body_snaps_to_the_frame_centre_and_edges() {
        let small = Transform {
            zoom: 5_000,
            ..Transform::IDENTITY
        };
        let (t, s) = drag(
            small,
            Handle::Body,
            (0.5, 0.5),
            (0.505, 0.495),
            base(),
            ASPECT,
            true,
        );
        assert_eq!((t.x, t.y), (0, 0));
        assert!(s.x && s.y && !s.angle);
        let (t, s) = drag(
            small,
            Handle::Body,
            (0.5, 0.5),
            (0.7, 0.5),
            base(),
            ASPECT,
            true,
        );
        assert!(!s.x);
        assert_eq!(t.x, 2_000);
        // Visible part's left edge lands on the frame edge: width = 0.5 * base.width.
        let w = base().width * 0.5;
        let want = (w / 2.0 - 0.5) * 10_000.0;
        let from = 0.5;
        let to = from + (want / 10_000.0) + 0.005;
        let (t, s) = drag(
            small,
            Handle::Body,
            (from, 0.5),
            (to, 0.5),
            base(),
            ASPECT,
            true,
        );
        assert!(!s.x, "edge snaps report no centre guide");
        assert!((f64::from(t.x) - want).abs() < 1.5, "{} vs {want}", t.x);
    }

    #[test]
    fn cmd_ctrl_turns_snapping_off() {
        let (t, s) = drag(
            Transform::IDENTITY,
            Handle::Body,
            (0.5, 0.5),
            (0.505, 0.495),
            base(),
            ASPECT,
            false,
        );
        assert_eq!((t.x, t.y), (50, -50));
        assert_eq!(s, Snapped::default());
    }

    #[test]
    fn corner_zoom_keeps_the_aspect() {
        let g = geometry(Transform::IDENTITY, base(), ASPECT);
        let c = g.centre;
        let from = g.corners[1];
        let to = (c.0 + (from.0 - c.0) * 1.5, c.1 + (from.1 - c.1) * 1.5);
        let start = Transform {
            crop: Crop::default(),
            ..Transform::IDENTITY
        };
        let (t, s) = drag(start, Handle::Corner(1), from, to, base(), ASPECT, true);
        assert_eq!(t.zoom, 15_000);
        assert_eq!(t.crop, Crop::default());
        assert_eq!(t.angle, 0);
        assert_eq!(s, Snapped::default());
    }

    #[test]
    fn edge_drag_crops_that_edge_only() {
        let b = base();
        let start = Transform::IDENTITY;
        let g0 = geometry(start, b, ASPECT);
        let from = g0.edges[3];
        let to = (from.0 + 0.1 * b.width, from.1);
        let (t, _) = drag(start, Handle::Edge(3), from, to, b, ASPECT, true);
        assert!((i32::from(t.crop.left as i16) - 1_000).abs() <= 1);
        assert_eq!((t.crop.top, t.crop.right, t.crop.bottom), (0, 0, 0));
        assert_eq!((t.zoom, t.x, t.y, t.angle), (10_000, 0, 0, 0));
        let g1 = geometry(t, b, ASPECT);
        assert!(close(g1.corners[1], g0.corners[1]));
        // Outward never goes below zero.
        let (t, _) = drag(
            start,
            Handle::Edge(3),
            from,
            (from.0 - 0.3, from.1),
            b,
            ASPECT,
            true,
        );
        assert_eq!(t.crop.left, 0);
    }

    #[test]
    fn edge_drag_follows_a_turned_picture() {
        let b = base();
        let start = Transform {
            angle: 9_000,
            ..Transform::IDENTITY
        };
        let g = geometry(start, b, ASPECT);
        // The top edge now sits on the right of the centre.
        assert!(g.edges[0].0 > g.centre.0);
        let from = g.edges[0];
        let to = (from.0 - 0.05, from.1);
        let (t, _) = drag(start, Handle::Edge(0), from, to, b, ASPECT, true);
        // 0.05 of the frame width, over the zoom-1 picture height.
        let want = 0.05 * ASPECT / b.height * 10_000.0;
        assert!((f64::from(t.crop.top) - want).abs() < 2.0, "{}", t.crop.top);
        assert_eq!((t.crop.left, t.crop.right, t.crop.bottom), (0, 0, 0));
    }

    #[test]
    fn rotate_follows_the_pointer_angle_and_snaps() {
        let g = geometry(Transform::IDENTITY, base(), ASPECT);
        let c = g.centre;
        let from = g.knob;
        let r = dist_a(from, c);
        let a = 88.0_f64.to_radians();
        // Knob is straight above: sweep clockwise by 88 degrees.
        let to = (c.0 + r * a.sin() / ASPECT, c.1 - r * a.cos());
        let (t, s) = drag(
            Transform::IDENTITY,
            Handle::Rotate,
            from,
            to,
            base(),
            ASPECT,
            true,
        );
        assert_eq!(t.angle, 9_000);
        assert!(s.angle);
        let (t, s) = drag(
            Transform::IDENTITY,
            Handle::Rotate,
            from,
            to,
            base(),
            ASPECT,
            false,
        );
        assert!((t.angle - 8_800).abs() <= 1, "{}", t.angle);
        assert!(!s.angle);
    }

    #[test]
    fn nudges_move_by_small_and_big_steps() {
        let t = nudge(Transform::IDENTITY, 1, -1, false);
        assert_eq!((t.x, t.y), (50, -50));
        let t = nudge(t, -1, 1, true);
        assert_eq!((t.x, t.y), (-450, 450));
        let t = nudge(
            Transform {
                x: Transform::OFFSET_MAX,
                ..Transform::IDENTITY
            },
            1,
            0,
            true,
        );
        assert_eq!(t.x, Transform::OFFSET_MAX);
    }

    #[test]
    fn edge_snap_reports_no_centre_guide() {
        let small = Transform {
            zoom: 5_000,
            ..Transform::IDENTITY
        };
        let w = base().width * 0.5;
        let want = (w / 2.0 - 0.5) * 10_000.0;
        let to = 0.5 + want / 10_000.0 + 0.005;
        let (t, s) = drag(
            small,
            Handle::Body,
            (0.5, 0.5),
            (to, 0.5),
            base(),
            ASPECT,
            true,
        );
        assert!((f64::from(t.x) - want).abs() < 1.5);
        assert!(!s.x);
    }

    #[test]
    fn non_finite_input_changes_nothing() {
        let start = Transform {
            zoom: 12_000,
            x: 300,
            ..Transform::IDENTITY
        };
        for h in [
            Handle::Body,
            Handle::Corner(0),
            Handle::Edge(1),
            Handle::Rotate,
        ] {
            let (t, s) = drag(
                start,
                h,
                (0.5, 0.5),
                (f64::NAN, f64::NAN),
                base(),
                ASPECT,
                true,
            );
            assert_eq!((t, s), (start, Snapped::default()));
            let (t, _) = drag(start, h, (0.5, 0.5), (0.6, 0.6), base(), f64::NAN, true);
            assert_eq!(t, start);
        }
        let g = geometry(start, base(), f64::NAN);
        assert!(g.centre.0.is_finite());
        assert_eq!(hit(&g, (0.5, 0.5), f64::NAN, 0.01), None);
    }

    fn visible_centre(t: Transform) -> (f64, f64) {
        geometry(t, base(), ASPECT).centre
    }

    #[test]
    fn turn_and_zoom_keep_the_visible_centre() {
        let start = Transform {
            crop: Crop {
                left: 4_000,
                ..Crop::default()
            },
            ..Transform::IDENTITY
        };
        let g = geometry(start, base(), ASPECT);
        let c0 = g.centre;
        let r = dist_a(g.knob, c0);
        let a = 30.0_f64.to_radians();
        let to = (c0.0 + r * a.sin() / ASPECT, c0.1 - r * a.cos());
        let (t, _) = drag(start, Handle::Rotate, g.knob, to, base(), ASPECT, false);
        assert!(t.angle != 0);
        assert!(close3(visible_centre(t), c0));
        let from = g.corners[1];
        let to = (c0.0 + (from.0 - c0.0) * 1.7, c0.1 + (from.1 - c0.1) * 1.7);
        let (t, _) = drag(start, Handle::Corner(1), from, to, base(), ASPECT, false);
        assert!(t.zoom > 10_000);
        assert!(close3(visible_centre(t), c0));
    }

    fn close3(a: (f64, f64), b: (f64, f64)) -> bool {
        (a.0 - b.0).abs() < 1e-3 && (a.1 - b.1).abs() < 1e-3
    }

    #[test]
    fn overlapping_handles_pick_the_nearest() {
        let g = geometry(
            Transform {
                zoom: 1_000,
                ..Transform::IDENTITY
            },
            base(),
            ASPECT,
        );
        // At 10 % zoom the corners lie close together; a big tolerance sees several.
        let p = (g.corners[2].0 - 0.001, g.corners[2].1 - 0.001);
        assert_eq!(hit(&g, p, ASPECT, 0.045), Some(Handle::Corner(2)));
    }

    #[test]
    fn rotate_wraps_around() {
        let start = Transform {
            angle: 17_500,
            ..Transform::IDENTITY
        };
        let g = geometry(start, base(), ASPECT);
        let c = g.centre;
        let r = dist_a(g.knob, c);
        let a = 10.0_f64.to_radians();
        let ang = (g.knob.1 - c.1).atan2((g.knob.0 - c.0) * ASPECT) + a;
        let to = (c.0 + r * ang.cos() / ASPECT, c.1 + r * ang.sin());
        let (t, _) = drag(start, Handle::Rotate, g.knob, to, base(), ASPECT, false);
        assert!((t.angle + 17_500).abs() <= 1, "{}", t.angle);
    }

    #[test]
    fn crop_pair_holds_at_the_limit() {
        let start = Transform {
            crop: Crop {
                right: 9_000,
                ..Crop::default()
            },
            ..Transform::IDENTITY
        };
        let g = geometry(start, base(), ASPECT);
        let from = g.edges[3];
        let (t, _) = drag(
            start,
            Handle::Edge(3),
            from,
            (from.0 + 5.0, from.1),
            base(),
            ASPECT,
            true,
        );
        assert_eq!((t.crop.left, t.crop.right), (500, 9_000));
    }

    fn handle() -> impl Strategy<Value = Handle> {
        prop_oneof![
            Just(Handle::Body),
            (0u8..4).prop_map(Handle::Corner),
            (0u8..4).prop_map(Handle::Edge),
            Just(Handle::Rotate),
        ]
    }

    proptest! {
        #[test]
        fn everything_is_clamped(
            h in handle(),
            fx in -3.0f64..3.0, fy in -3.0f64..3.0,
            tx in -30.0f64..30.0, ty in -30.0f64..30.0,
            angle in -18_000i32..18_000,
            zoom in 1_000u32..100_000,
            snap in any::<bool>(),
        ) {
            let start = Transform { angle, zoom, ..Transform::IDENTITY };
            let (t, _) = drag(start, h, (fx, fy), (tx, ty), base(), ASPECT, snap);
            prop_assert!(t.is_valid(), "{t:?}");
            prop_assert_eq!(t, t.clamped());
            let n = nudge(t, 1, 1, true);
            prop_assert!(n.is_valid());
        }
    }
}
