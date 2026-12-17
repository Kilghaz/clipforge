//! View model of the crop area window (#32, ADR-0022): all the maths of
//! hit testing, moving, resizing and drawing the crop rectangle, free of
//! any window code (AGENTS.md rule 11).
//!
//! Coordinates are fractions (0..=1) of the picture as shown in the window,
//! i.e. with the library turn applied. The locked shape is the project's
//! frame aspect in PIXELS: `w * picture_aspect / h == frame_aspect`.
// Used by the crop window (ST-11); until then only the tests call it.
#![allow(dead_code)]

use clipforge_core::crop::CROP_ONE;
use clipforge_core::project::Quarter;
use clipforge_core::{Aspect, CropArea};

/// Smallest side as a fraction of the picture.
const MIN: f64 = CropArea::MIN_SIZE as f64 / CROP_ONE as f64;
/// Arrow key step: 1 % of the picture.
const STEP: f64 = 0.01;
/// A stored area counts as frame-shaped within this relative deviation.
const FRAME_TOLERANCE: f64 = 0.005;

/// A rectangle in fractions of the shown picture.
#[derive(Copy, Clone, Debug, PartialEq)]
pub(crate) struct Rect01 {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

impl Rect01 {
    fn right(self) -> f64 {
        self.x + self.w
    }
    fn bottom(self) -> f64 {
        self.y + self.h
    }
    fn cx(self) -> f64 {
        self.x + self.w / 2.0
    }
    fn cy(self) -> f64 {
        self.y + self.h / 2.0
    }

    /// Sides at least `MIN`, at most 1, and inside 0..=1.
    fn sanitised(self) -> Rect01 {
        let w = fit(self.w, MIN, 1.0);
        let h = fit(self.h, MIN, 1.0);
        Rect01 {
            x: fit(self.x, 0.0, 1.0 - w),
            y: fit(self.y, 0.0, 1.0 - h),
            w,
            h,
        }
    }
}

/// What the pointer is on.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum Grip {
    Body,
    N,
    NE,
    E,
    SE,
    S,
    SW,
    W,
    NW,
    Outside,
}

/// The eight grips, in clockwise order from the top.
pub(crate) const HANDLES: [Grip; 8] = [
    Grip::N,
    Grip::NE,
    Grip::E,
    Grip::SE,
    Grip::S,
    Grip::SW,
    Grip::W,
    Grip::NW,
];

impl Grip {
    fn has_north(self) -> bool {
        matches!(self, Grip::N | Grip::NE | Grip::NW)
    }
    fn has_south(self) -> bool {
        matches!(self, Grip::S | Grip::SE | Grip::SW)
    }
    fn has_east(self) -> bool {
        matches!(self, Grip::E | Grip::NE | Grip::SE)
    }
    fn has_west(self) -> bool {
        matches!(self, Grip::W | Grip::NW | Grip::SW)
    }
    fn is_corner(self) -> bool {
        matches!(self, Grip::NE | Grip::SE | Grip::SW | Grip::NW)
    }
    /// Position of a handle on the rectangle.
    fn position(self, r: Rect01) -> (f64, f64) {
        let x = if self.has_west() {
            r.x
        } else if self.has_east() {
            r.right()
        } else {
            r.cx()
        };
        let y = if self.has_north() {
            r.y
        } else if self.has_south() {
            r.bottom()
        } else {
            r.cy()
        };
        (x, y)
    }
}

/// Whether the rectangle is locked to the frame shape or free.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum Shape {
    Frame,
    Free,
}

/// Editing state of the crop area window.
#[derive(Copy, Clone, Debug, PartialEq)]
pub(crate) struct CropEdit {
    pub rect: Rect01,
    pub shape: Shape,
    /// Shown picture width / height in pixels.
    pub picture_aspect: f64,
    /// Project frame aspect (16/9 with no project).
    pub frame_aspect: f64,
}

/// Modifier keys held during a drag.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Modifiers {
    pub shift: bool,
    pub alt: bool,
}

/// A running pointer gesture.
#[derive(Copy, Clone, Debug, PartialEq)]
pub(crate) struct Drag {
    grip: Grip,
    start: (f64, f64),
    rect0: Rect01,
    /// Pixel aspect of the rectangle at press (the lock of Shift in free mode).
    aspect0: f64,
    /// Dead zone (fractions of width and height) of an outside press.
    dead: (f64, f64),
}

/// `v` within `lo..=hi`; `lo` wins when the range is empty. Never panics.
fn fit(v: f64, lo: f64, hi: f64) -> f64 {
    v.min(hi).max(lo)
}

impl CropEdit {
    /// Initial rect: the stored area, else `whole_photo()` of the frame
    /// shape. The shape starts as Frame when the stored area has the frame
    /// aspect (within 0.5 %) or none is stored, else Free.
    pub(crate) fn open(stored: Option<Rect01>, picture_aspect: f64, frame_aspect: f64) -> CropEdit {
        let mut edit = CropEdit {
            rect: Rect01 {
                x: 0.0,
                y: 0.0,
                w: 1.0,
                h: 1.0,
            },
            shape: Shape::Frame,
            picture_aspect,
            frame_aspect,
        };
        match stored {
            Some(rect) => {
                let rect = rect.sanitised();
                let aspect = rect.w * picture_aspect / rect.h;
                // Saving rounds to the 1/10 000 grid: allow for it on both sides.
                let grid =
                    1.0 / (rect.w * f64::from(CROP_ONE)) + 1.0 / (rect.h * f64::from(CROP_ONE));
                let frame =
                    (aspect - frame_aspect).abs() <= (FRAME_TOLERANCE + grid) * frame_aspect;
                edit.rect = rect;
                edit.shape = if frame { Shape::Frame } else { Shape::Free };
            }
            None => edit.whole_photo(),
        }
        edit
    }

    /// Pixel aspect of the rectangle.
    fn rect_aspect(&self) -> f64 {
        self.rect.w * self.picture_aspect / self.rect.h
    }

    /// `h / w` in fractions for a locked pixel `aspect`.
    fn k_for(&self, aspect: f64) -> Option<f64> {
        let k = self.picture_aspect / aspect;
        (aspect.is_finite() && aspect > 0.0 && k.is_finite() && k > 0.0).then_some(k)
    }

    /// `h / w` of the locked shape, `None` when free.
    fn lock_k(&self) -> Option<f64> {
        match self.shape {
            Shape::Frame => self.k_for(self.frame_aspect),
            Shape::Free => None,
        }
    }

    /// The hit tolerance as fractions of the picture width and height.
    fn tolerance_xy(&self, tolerance: f64) -> (f64, f64) {
        let px = tolerance * self.picture_aspect.min(1.0);
        (px / self.picture_aspect, px)
    }

    /// What is under the pointer: handles beat the body; `tolerance` is a
    /// fraction of the shorter shown side.
    pub(crate) fn hit(&self, x: f64, y: f64, tolerance: f64) -> Grip {
        let (tx, ty) = self.tolerance_xy(tolerance);
        let mut best: Option<(f64, Grip)> = None;
        for grip in HANDLES {
            let (hx, hy) = grip.position(self.rect);
            let (nx, ny) = ((x - hx).abs() / tx, (y - hy).abs() / ty);
            if nx <= 1.0 && ny <= 1.0 {
                let distance = nx * nx + ny * ny;
                if best.is_none_or(|(d, _)| distance < d) {
                    best = Some((distance, grip));
                }
            }
        }
        if let Some((_, grip)) = best {
            return grip;
        }
        let r = self.rect;
        if x >= r.x && x <= r.right() && y >= r.y && y <= r.bottom() {
            Grip::Body
        } else {
            Grip::Outside
        }
    }

    /// Starts a gesture; pressing outside begins drawing a new rect at (x, y).
    /// Moves of an outside press within `tolerance` of the press point are
    /// ignored by `drag`, so a click without movement never replaces the crop.
    pub(crate) fn press(&self, x: f64, y: f64, tolerance: f64) -> Drag {
        let grip = self.hit(x, y, tolerance);
        let rect0 = if grip == Grip::Outside {
            Rect01 {
                x,
                y,
                w: 0.0,
                h: 0.0,
            }
        } else {
            self.rect
        };
        Drag {
            grip,
            start: (x, y),
            rect0,
            aspect0: self.rect_aspect(),
            dead: self.tolerance_xy(tolerance),
        }
    }

    /// Moves, resizes or draws for the current pointer. Shift flips the
    /// shape lock for this drag, Alt works about the centre. Read per move.
    pub(crate) fn drag(&mut self, d: &Drag, x: f64, y: f64, m: Modifiers) {
        let (dx, dy) = (x - d.start.0, y - d.start.1);
        let r0 = d.rect0;
        if d.grip == Grip::Outside && dx.abs() <= d.dead.0 && dy.abs() <= d.dead.1 {
            return;
        }
        let k = match (self.shape, m.shift) {
            (Shape::Frame, false) => self.k_for(self.frame_aspect),
            (Shape::Free, true) => self.k_for(d.aspect0),
            _ => None,
        };
        let rect = match d.grip {
            Grip::Body => Rect01 {
                x: fit(r0.x + dx, 0.0, 1.0 - r0.w),
                y: fit(r0.y + dy, 0.0, 1.0 - r0.h),
                ..r0
            },
            Grip::Outside => corner_rect((r0.x, r0.y), (x, y), m.alt, k, None),
            g if g.is_corner() => {
                let (cx, cy) = g.position(r0);
                let opposite = if m.alt {
                    (r0.cx(), r0.cy())
                } else {
                    (r0.x + r0.right() - cx, r0.y + r0.bottom() - cy)
                };
                corner_rect(opposite, (cx + dx, cy + dy), m.alt, k, Some((r0.w, r0.h)))
            }
            g => edge_rect(r0, g, (dx, dy), m.alt, k),
        };
        self.rect = rect.sanitised();
    }

    /// Arrow keys: `dx`, `dy` in {-1, 0, 1}. Without shift the rect moves
    /// 1 % of the picture; with shift width (left/right) or height (up/down)
    /// change by 1 %, anchored top-left; a locked shape keeps its aspect.
    pub(crate) fn nudge(&mut self, dx: i32, dy: i32, shift: bool) {
        let r = self.rect;
        if !shift {
            self.rect = Rect01 {
                x: fit(r.x + f64::from(dx) * STEP, 0.0, 1.0 - r.w),
                y: fit(r.y + f64::from(dy) * STEP, 0.0, 1.0 - r.h),
                ..r
            };
            return;
        }
        let k = self.lock_k();
        let next = if dx != 0 {
            let w = r.w + f64::from(dx) * STEP;
            match k {
                Some(k) => {
                    let w = fit(w, MIN.max(MIN / k), (1.0 - r.x).min((1.0 - r.y) / k));
                    Rect01 { w, h: w * k, ..r }
                }
                None => Rect01 {
                    w: fit(w, MIN, 1.0 - r.x),
                    ..r
                },
            }
        } else if dy != 0 {
            let h = r.h + f64::from(dy) * STEP;
            match k {
                Some(k) => {
                    let h = fit(h, MIN.max(MIN * k), (1.0 - r.y).min((1.0 - r.x) * k));
                    Rect01 { w: h / k, h, ..r }
                }
                None => Rect01 {
                    h: fit(h, MIN, 1.0 - r.y),
                    ..r
                },
            }
        } else {
            r
        };
        self.rect = next.sanitised();
    }

    /// Switches the shape. Frame keeps the centre and the area as far as
    /// possible, reshapes to the frame aspect, then fits inside.
    pub(crate) fn set_shape(&mut self, shape: Shape) {
        self.shape = shape;
        if shape == Shape::Free {
            return;
        }
        let Some(k) = self.k_for(self.frame_aspect) else {
            return;
        };
        let r = self.rect;
        let mut w = (r.w * r.h / k).sqrt();
        let mut h = w * k;
        let shrink = (1.0 / w).min(1.0 / h).min(1.0);
        w *= shrink;
        h *= shrink;
        let grow = (MIN / w).max(MIN / h).max(1.0);
        w *= grow;
        h *= grow;
        self.rect = Rect01 {
            x: r.cx() - w / 2.0,
            y: r.cy() - h / 2.0,
            w,
            h,
        }
        .sanitised();
    }

    /// The largest rect of the current shape, centred (Free: the picture).
    pub(crate) fn whole_photo(&mut self) {
        let (w, h) = match self.lock_k() {
            Some(k) if k >= 1.0 => (1.0 / k, 1.0),
            Some(k) => (1.0, k),
            None => (1.0, 1.0),
        };
        self.rect = Rect01 {
            x: (1.0 - w) / 2.0,
            y: (1.0 - h) / 2.0,
            w,
            h,
        };
    }

    /// Back to the stored orientation (undo the library turn).
    pub(crate) fn to_area(self, turn: Quarter) -> CropArea {
        let unit = f64::from(CROP_ONE);
        let q = |v: f64| (v * unit).round().clamp(0.0, unit) as u16;
        CropArea {
            x: q(self.rect.x),
            y: q(self.rect.y),
            width: q(self.rect.w),
            height: q(self.rect.h),
        }
        .clamped()
        .rotated(turn.inverse())
    }
}

/// Resizes by a corner (or draws): `anchor` stays (the centre with `alt`),
/// the other corner follows `pointer`. `rel` is the size at press, used to
/// pick the dominant axis when locked.
fn corner_rect(
    anchor: (f64, f64),
    pointer: (f64, f64),
    alt: bool,
    k: Option<f64>,
    rel: Option<(f64, f64)>,
) -> Rect01 {
    let (wmin, hmin) = match k {
        Some(k) => {
            let w = MIN.max(MIN / k);
            (w, w * k)
        }
        None => (MIN, MIN),
    };
    let (ax, ay) = if alt {
        (
            fit(anchor.0, wmin / 2.0, 1.0 - wmin / 2.0),
            fit(anchor.1, hmin / 2.0, 1.0 - hmin / 2.0),
        )
    } else {
        anchor
    };
    let room = |a: f64, s: f64| {
        if alt {
            2.0 * a.min(1.0 - a)
        } else if s > 0.0 {
            1.0 - a
        } else {
            a
        }
    };
    let mut sx = if pointer.0 >= ax { 1.0 } else { -1.0 };
    let mut sy = if pointer.1 >= ay { 1.0 } else { -1.0 };
    if !alt {
        if room(ax, sx) < wmin {
            sx = -sx;
        }
        if room(ay, sy) < hmin {
            sy = -sy;
        }
    }
    let spread = if alt { 2.0 } else { 1.0 };
    let (ex, ey) = (
        (pointer.0 - ax).abs() * spread,
        (pointer.1 - ay).abs() * spread,
    );
    let (rx, ry) = (room(ax, sx), room(ay, sy));
    let (w, h) = match k {
        None => (fit(ex, wmin, rx), fit(ey, hmin, ry)),
        Some(k) => {
            let wide = match rel {
                Some((w0, h0)) if w0 > 0.0 && h0 > 0.0 => ex / w0 >= ey / h0,
                _ => ex >= ey / k,
            };
            let want = if wide { ex } else { ey / k };
            let w = fit(want, wmin, rx.min(ry / k));
            (w, w * k)
        }
    };
    let place = |a: f64, s: f64, size: f64| {
        if alt {
            a - size / 2.0
        } else if s > 0.0 {
            a
        } else {
            a - size
        }
    };
    Rect01 {
        x: place(ax, sx, w),
        y: place(ay, sy, h),
        w,
        h,
    }
}

/// Resizes along one axis: `lo..hi` is the extent at press, `e` the pointer
/// position of the dragged edge. Returns `(start, size)`.
fn axis_resize(
    (lo, hi): (f64, f64),
    high_side: bool,
    e: f64,
    alt: bool,
    min: f64,
    max_extra: f64,
) -> (f64, f64) {
    let c = (lo + hi) / 2.0;
    if alt {
        let size = fit(
            2.0 * (e - c).abs(),
            min,
            (2.0 * c.min(1.0 - c)).min(max_extra),
        );
        (c - size / 2.0, size)
    } else if high_side {
        (lo, fit(e - lo, min, (1.0 - lo).min(max_extra)))
    } else {
        let size = fit(hi - e, min, hi.min(max_extra));
        (hi - size, size)
    }
}

/// Resizes by an edge; locked shapes change the other side about the
/// rect's centre line.
fn edge_rect(r0: Rect01, grip: Grip, (dx, dy): (f64, f64), alt: bool, k: Option<f64>) -> Rect01 {
    if matches!(grip, Grip::E | Grip::W) {
        let high = grip == Grip::E;
        let e = if high { r0.right() } else { r0.x } + dx;
        let (min, max_extra) = match k {
            Some(k) => (MIN.max(MIN / k), 2.0 * r0.cy().min(1.0 - r0.cy()) / k),
            None => (MIN, f64::INFINITY),
        };
        let (x, w) = axis_resize((r0.x, r0.right()), high, e, alt, min, max_extra);
        match k {
            Some(k) => Rect01 {
                x,
                y: r0.cy() - w * k / 2.0,
                w,
                h: w * k,
            },
            None => Rect01 { x, w, ..r0 },
        }
    } else {
        let high = grip == Grip::S;
        let e = if high { r0.bottom() } else { r0.y } + dy;
        let (min, max_extra) = match k {
            Some(k) => (MIN.max(MIN * k), 2.0 * r0.cx().min(1.0 - r0.cx()) * k),
            None => (MIN, f64::INFINITY),
        };
        let (y, h) = axis_resize((r0.y, r0.bottom()), high, e, alt, min, max_extra);
        match k {
            Some(k) => Rect01 {
                x: r0.cx() - h / k / 2.0,
                y,
                w: h / k,
                h,
            },
            None => Rect01 { y, h, ..r0 },
        }
    }
}

/// Stored area -> shown rect (applies the library turn).
pub(crate) fn shown_rect(area: CropArea, turn: Quarter) -> Rect01 {
    let a = area.rotated(turn);
    let unit = f64::from(CROP_ONE);
    Rect01 {
        x: f64::from(a.x) / unit,
        y: f64::from(a.y) / unit,
        w: f64::from(a.width) / unit,
        h: f64::from(a.height) / unit,
    }
}

/// Label of the frame shape in the segmented control: "16:9", "9:16", ...
pub(crate) fn frame_label(aspect: Aspect) -> String {
    let ratio = aspect.ratio();
    for q in 1..=20_u32 {
        let p = (ratio * f64::from(q)).round();
        if p >= 1.0 && (p / f64::from(q) - ratio).abs() < 1e-3 {
            return format!("{p}:{q}");
        }
    }
    format!("{ratio:.2}:1")
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    const FA: f64 = 16.0 / 9.0;
    const TOL: f64 = 0.02;
    const NONE: Modifiers = Modifiers {
        shift: false,
        alt: false,
    };
    const SHIFT: Modifiers = Modifiers {
        shift: true,
        alt: false,
    };
    const ALT: Modifiers = Modifiers {
        shift: false,
        alt: true,
    };
    const SHIFT_ALT: Modifiers = Modifiers {
        shift: true,
        alt: true,
    };

    fn rect(x: f64, y: f64, w: f64, h: f64) -> Rect01 {
        Rect01 { x, y, w, h }
    }

    fn edit(pa: f64, shape: Shape, r: Rect01) -> CropEdit {
        CropEdit {
            rect: r,
            shape,
            picture_aspect: pa,
            frame_aspect: FA,
        }
    }

    fn aspect(e: &CropEdit) -> f64 {
        e.rect.w * e.picture_aspect / e.rect.h
    }

    fn assert_close(a: f64, b: f64) {
        assert!((a - b).abs() < 1e-9, "{a} != {b}");
    }

    fn assert_inside(r: Rect01) {
        assert!(r.x >= -1e-9 && r.y >= -1e-9, "{r:?}");
        assert!(r.right() <= 1.0 + 1e-9 && r.bottom() <= 1.0 + 1e-9, "{r:?}");
        assert!(r.w >= MIN - 1e-9 && r.h >= MIN - 1e-9, "{r:?}");
    }

    /// A 3:2 picture with a free rect in the middle.
    fn free() -> CropEdit {
        edit(1.5, Shape::Free, rect(0.3, 0.3, 0.4, 0.4))
    }

    /// A 3:2 picture with a frame-shaped rect in the middle.
    fn framed() -> CropEdit {
        let h = 0.4;
        let w = h * FA / 1.5;
        edit(1.5, Shape::Frame, rect(0.3, 0.3, w, h))
    }

    fn drag_to(e: &mut CropEdit, from: (f64, f64), to: (f64, f64), m: Modifiers) {
        let d = e.press(from.0, from.1, 0.001);
        e.drag(&d, to.0, to.1, m);
    }

    #[test]
    fn hit_finds_every_grip() {
        let e = free();
        let r = e.rect;
        for grip in HANDLES {
            let (x, y) = grip.position(r);
            assert_eq!(e.hit(x, y, TOL), grip, "{grip:?}");
            // A little off still counts.
            assert_eq!(e.hit(x + 0.003, y - 0.003, TOL), grip, "{grip:?} near");
        }
        assert_eq!(e.hit(0.5, 0.5, TOL), Grip::Body);
        assert_eq!(e.hit(0.1, 0.1, TOL), Grip::Outside);
        assert_eq!(e.hit(0.5, 0.9, TOL), Grip::Outside);
    }

    #[test]
    fn hit_tolerance_is_a_fraction_of_the_shorter_side() {
        // Landscape picture: the shorter side is the height, so the same
        // tolerance is smaller as a fraction of the width.
        let e = free();
        let (tx, ty) = e.tolerance_xy(0.1);
        assert_close(ty, 0.1);
        assert_close(tx, 0.1 / 1.5);
        // Portrait picture: the shorter side is the width.
        let p = edit(0.5, Shape::Free, rect(0.3, 0.3, 0.4, 0.4));
        let (tx, ty) = p.tolerance_xy(0.1);
        assert_close(tx, 0.1);
        assert_close(ty, 0.05);
    }

    #[test]
    fn hit_handles_win_over_the_body_and_small_rects_stay_usable() {
        let e = edit(1.5, Shape::Free, rect(0.4, 0.4, 0.02, 0.02));
        assert_eq!(e.hit(0.41, 0.41, 0.001), Grip::Body);
        // Overlapping handles: the nearest wins.
        assert_eq!(e.hit(0.4, 0.4, 0.05), Grip::NW);
        assert_eq!(e.hit(0.42, 0.42, 0.05), Grip::SE);
    }

    #[test]
    fn body_drag_is_clamped_at_all_four_sides() {
        let mut e = free();
        drag_to(&mut e, (0.5, 0.5), (-5.0, 0.5), NONE);
        assert_close(e.rect.x, 0.0);
        let mut e = free();
        drag_to(&mut e, (0.5, 0.5), (5.0, 0.5), NONE);
        assert_close(e.rect.right(), 1.0);
        let mut e = free();
        drag_to(&mut e, (0.5, 0.5), (0.5, -5.0), NONE);
        assert_close(e.rect.y, 0.0);
        let mut e = free();
        drag_to(&mut e, (0.5, 0.5), (0.5, 5.0), NONE);
        assert_close(e.rect.bottom(), 1.0);
        let mut e = free();
        drag_to(&mut e, (0.5, 0.5), (0.55, 0.45), NONE);
        assert_close(e.rect.x, 0.35);
        assert_close(e.rect.y, 0.25);
    }

    #[test]
    fn free_handles_move_only_their_sides() {
        let cases = [
            (Grip::N, rect(0.3, 0.2, 0.4, 0.5)),
            (Grip::S, rect(0.3, 0.3, 0.4, 0.5)),
            (Grip::E, rect(0.3, 0.3, 0.5, 0.4)),
            (Grip::W, rect(0.2, 0.3, 0.5, 0.4)),
            (Grip::NE, rect(0.3, 0.2, 0.5, 0.5)),
            (Grip::SE, rect(0.3, 0.3, 0.5, 0.5)),
            (Grip::SW, rect(0.2, 0.3, 0.5, 0.5)),
            (Grip::NW, rect(0.2, 0.2, 0.5, 0.5)),
        ];
        for (grip, expected) in cases {
            let mut e = free();
            let (x, y) = grip.position(e.rect);
            let d = e.press(x, y, 0.001);
            assert_eq!(d.grip, grip);
            // Outward by 0.1 on every side the grip owns.
            let ox = if grip.has_east() {
                0.1
            } else if grip.has_west() {
                -0.1
            } else {
                0.0
            };
            let oy = if grip.has_south() {
                0.1
            } else if grip.has_north() {
                -0.1
            } else {
                0.0
            };
            e.drag(&d, x + ox, y + oy, NONE);
            let (a, b) = (e.rect, expected);
            assert!(
                (a.x - b.x).abs() < 1e-9
                    && (a.y - b.y).abs() < 1e-9
                    && (a.w - b.w).abs() < 1e-9
                    && (a.h - b.h).abs() < 1e-9,
                "{grip:?}: {a:?} != {b:?}"
            );
        }
    }

    #[test]
    fn free_handles_stop_at_min_size_and_the_picture() {
        for grip in HANDLES {
            let mut e = free();
            let (x, y) = grip.position(e.rect);
            let d = e.press(x, y, 0.001);
            // Far inward, then far outward: never below min, never outside.
            for (tx, ty) in [(0.5, 0.5), (-4.0, -4.0), (4.0, 4.0)] {
                e.drag(&d, tx, ty, NONE);
                assert_inside(e.rect);
            }
        }
        let mut e = free();
        drag_to(&mut e, (0.7, 0.5), (0.0, 0.5), NONE);
        assert_close(e.rect.w, MIN);
    }

    #[test]
    fn corner_crossing_the_anchor_flips_the_rect() {
        let mut e = free();
        drag_to(&mut e, (0.7, 0.7), (0.1, 0.1), NONE);
        assert_close(e.rect.x, 0.1);
        assert_close(e.rect.right(), 0.3);
        assert_close(e.rect.y, 0.1);
        assert_close(e.rect.bottom(), 0.3);
    }

    #[test]
    fn locked_handles_keep_the_aspect() {
        for grip in HANDLES {
            for target in [(0.8, 0.9), (0.1, 0.2), (0.5, 0.5), (-3.0, 4.0), (3.0, -4.0)] {
                let mut e = framed();
                let (x, y) = grip.position(e.rect);
                let d = e.press(x, y, 0.001);
                e.drag(&d, target.0, target.1, NONE);
                assert!(
                    (aspect(&e) - FA).abs() < 1e-6,
                    "{grip:?} {target:?}: {}",
                    aspect(&e)
                );
                assert_inside(e.rect);
            }
        }
    }

    #[test]
    fn locked_corner_follows_the_larger_relative_change() {
        let mut e = framed();
        let r = e.rect;
        // Pull the SE corner mostly to the right: the width follows.
        let (x, y) = Grip::SE.position(r);
        let d = e.press(x, y, 0.001);
        e.drag(&d, x + 0.1, y + 0.001, NONE);
        assert_close(e.rect.x, r.x);
        assert_close(e.rect.y, r.y);
        assert_close(e.rect.w, r.w + 0.1);
        // Mostly down: the height follows.
        let mut e = framed();
        let d = e.press(x, y, 0.001);
        e.drag(&d, x + 0.001, y + 0.1, NONE);
        assert_close(e.rect.h, r.h + 0.1);
    }

    #[test]
    fn locked_corner_is_clamped_by_the_picture_keeping_the_aspect() {
        let mut e = framed();
        let (x, y) = Grip::SE.position(e.rect);
        let d = e.press(x, y, 0.001);
        e.drag(&d, 9.0, 9.0, NONE);
        assert!((aspect(&e) - FA).abs() < 1e-6);
        assert_inside(e.rect);
        let touches = (e.rect.right() - 1.0).abs() < 1e-9 || (e.rect.bottom() - 1.0).abs() < 1e-9;
        assert!(touches, "{:?}", e.rect);
    }

    #[test]
    fn locked_edge_changes_the_other_side_about_the_centre_line() {
        let mut e = framed();
        let r = e.rect;
        let (x, y) = Grip::E.position(r);
        let d = e.press(x, y, 0.001);
        e.drag(&d, x + 0.1, y, NONE);
        assert_close(e.rect.cy(), r.cy());
        assert_close(e.rect.x, r.x);
        assert_close(e.rect.w, r.w + 0.1);
        let mut e = framed();
        let (x, y) = Grip::N.position(r);
        let d = e.press(x, y, 0.001);
        e.drag(&d, x, y - 0.05, NONE);
        assert_close(e.rect.cx(), r.cx());
        assert_close(e.rect.bottom(), r.bottom());
        assert_close(e.rect.h, r.h + 0.05);
    }

    #[test]
    fn alt_resizes_about_the_centre() {
        for grip in HANDLES {
            for shape in [Shape::Free, Shape::Frame] {
                let mut e = if shape == Shape::Free {
                    free()
                } else {
                    framed()
                };
                let (cx, cy) = (e.rect.cx(), e.rect.cy());
                let (x, y) = grip.position(e.rect);
                let d = e.press(x, y, 0.001);
                for (tx, ty) in [(x + 0.04, y + 0.03), (x - 0.04, y - 0.03), (4.0, 4.0)] {
                    e.drag(&d, tx, ty, ALT);
                    assert_close(e.rect.cx(), cx);
                    assert_close(e.rect.cy(), cy);
                    assert_inside(e.rect);
                }
            }
        }
    }

    #[test]
    fn alt_corner_doubles_the_pointer_distance() {
        let mut e = free();
        let (x, y) = Grip::SE.position(e.rect);
        let d = e.press(x, y, 0.001);
        e.drag(&d, x + 0.05, y + 0.05, ALT);
        assert_close(e.rect.w, 0.5);
        assert_close(e.rect.h, 0.5);
    }

    #[test]
    fn shift_flips_the_lock_both_ways() {
        // Frame shape, Shift: free.
        let mut e = framed();
        let (x, y) = Grip::SE.position(e.rect);
        let d = e.press(x, y, 0.001);
        e.drag(&d, x + 0.1, y, SHIFT);
        assert!((aspect(&e) - FA).abs() > 0.1);
        // Free shape, Shift: keeps the aspect the rect had at press.
        let mut e = free();
        let before = aspect(&e);
        let (x, y) = Grip::SE.position(e.rect);
        let d = e.press(x, y, 0.001);
        e.drag(&d, x + 0.1, y + 0.02, SHIFT);
        assert!((aspect(&e) - before).abs() < 1e-6);
        // The shape itself does not change.
        assert_eq!(e.shape, Shape::Free);
    }

    #[test]
    fn releasing_shift_mid_drag_returns_at_once() {
        let mut e = framed();
        let (x, y) = Grip::SE.position(e.rect);
        let d = e.press(x, y, 0.001);
        e.drag(&d, x + 0.1, y, SHIFT);
        let free_rect = e.rect;
        e.drag(&d, x + 0.1, y, NONE);
        assert!((aspect(&e) - FA).abs() < 1e-6);
        assert_ne!(e.rect, free_rect);
        // And back.
        e.drag(&d, x + 0.1, y, SHIFT);
        assert_eq!(e.rect, free_rect);
    }

    #[test]
    fn shift_and_alt_together() {
        let mut e = framed();
        let (cx, cy) = (e.rect.cx(), e.rect.cy());
        let (x, y) = Grip::SE.position(e.rect);
        let d = e.press(x, y, 0.001);
        e.drag(&d, x + 0.1, y + 0.01, SHIFT_ALT);
        assert_close(e.rect.cx(), cx);
        assert_close(e.rect.cy(), cy);
        assert!((aspect(&e) - FA).abs() > 0.05, "free about the centre");
        let mut e = free();
        let before = aspect(&e);
        let (cx, cy) = (e.rect.cx(), e.rect.cy());
        let (x, y) = Grip::NW.position(e.rect);
        let d = e.press(x, y, 0.001);
        e.drag(&d, x - 0.05, y - 0.02, SHIFT_ALT);
        assert_close(e.rect.cx(), cx);
        assert_close(e.rect.cy(), cy);
        assert!((aspect(&e) - before).abs() < 1e-6);
    }

    #[test]
    fn drawing_a_new_rect_in_each_direction() {
        for (to, expected) in [
            ((0.6, 0.7), rect(0.2, 0.3, 0.4, 0.4)),
            ((0.1, 0.7), rect(0.1, 0.3, 0.1, 0.4)),
            ((0.6, 0.1), rect(0.2, 0.1, 0.4, 0.2)),
            ((0.1, 0.1), rect(0.1, 0.1, 0.1, 0.2)),
        ] {
            let mut e = edit(1.5, Shape::Free, rect(0.6, 0.6, 0.3, 0.3));
            drag_to(&mut e, (0.2, 0.3), to, NONE);
            let (a, b) = (e.rect, expected);
            assert!(
                (a.x - b.x).abs() < 1e-9
                    && (a.y - b.y).abs() < 1e-9
                    && (a.w - b.w).abs() < 1e-9
                    && (a.h - b.h).abs() < 1e-9,
                "{to:?}: {a:?} != {b:?}"
            );
        }
    }

    #[test]
    fn drawing_locked_keeps_the_aspect_in_each_direction() {
        for to in [
            (0.8, 0.9),
            (0.05, 0.9),
            (0.8, 0.05),
            (0.05, 0.05),
            (9.0, 9.0),
        ] {
            let mut e = framed();
            e.rect = rect(0.7, 0.7, 0.2, 0.2 * 1.5 / FA);
            drag_to(&mut e, (0.3, 0.4), to, NONE);
            assert!((aspect(&e) - FA).abs() < 1e-6, "{to:?}");
            assert_inside(e.rect);
        }
        // The press point is the anchor.
        let mut e = framed();
        e.rect = rect(0.7, 0.7, 0.2, 0.2 * 1.5 / FA);
        drag_to(&mut e, (0.3, 0.4), (0.6, 0.5), NONE);
        assert_close(e.rect.x, 0.3);
        assert_close(e.rect.y, 0.4);
    }

    #[test]
    fn drawing_from_the_centre_with_alt() {
        let mut e = edit(1.5, Shape::Free, rect(0.6, 0.6, 0.3, 0.3));
        drag_to(&mut e, (0.5, 0.5), (0.6, 0.55), ALT);
        assert_close(e.rect.cx(), 0.5);
        assert_close(e.rect.cy(), 0.5);
        assert_close(e.rect.w, 0.2);
        assert_close(e.rect.h, 0.1);
    }

    #[test]
    fn drawing_shift_in_free_mode_keeps_the_old_aspect() {
        let mut e = edit(1.5, Shape::Free, rect(0.6, 0.6, 0.3, 0.3));
        let before = aspect(&e);
        drag_to(&mut e, (0.1, 0.1), (0.4, 0.2), SHIFT);
        assert!((aspect(&e) - before).abs() < 1e-6);
    }

    #[test]
    fn drawing_a_tiny_rect_gets_the_min_size_even_at_the_border() {
        let mut e = edit(1.5, Shape::Free, rect(0.7, 0.7, 0.2, 0.2));
        drag_to(&mut e, (0.5, 0.5), (0.5, 0.51), NONE);
        assert_close(e.rect.w, MIN);
        assert_close(e.rect.h, MIN);
        let mut e = free();
        drag_to(&mut e, (1.0, 1.0), (1.0, 0.99), NONE);
        assert_inside(e.rect);
        let mut e = framed();
        drag_to(&mut e, (0.0, 0.0), (0.0, 0.01), NONE);
        assert_inside(e.rect);
        assert!((aspect(&e) - FA).abs() < 1e-6);
    }

    #[test]
    fn arrows_move_one_percent_and_clamp() {
        let mut e = free();
        e.nudge(1, 0, false);
        assert_close(e.rect.x, 0.31);
        e.nudge(0, -1, false);
        assert_close(e.rect.y, 0.29);
        e.nudge(-1, 1, false);
        assert_eq!(e.rect, rect(0.3, 0.3, 0.4, 0.4));
        let mut e = edit(1.5, Shape::Free, rect(0.0, 0.0, 0.4, 0.4));
        e.nudge(-1, -1, false);
        assert_eq!(e.rect, rect(0.0, 0.0, 0.4, 0.4));
        let mut e = edit(1.5, Shape::Free, rect(0.6, 0.6, 0.4, 0.4));
        e.nudge(1, 1, false);
        assert_eq!(e.rect, rect(0.6, 0.6, 0.4, 0.4));
    }

    #[test]
    fn shift_arrows_resize_free_and_locked() {
        let mut e = free();
        e.nudge(1, 0, true);
        assert_close(e.rect.w, 0.41);
        assert_close(e.rect.h, 0.4);
        e.nudge(0, -1, true);
        assert_close(e.rect.w, 0.41);
        assert_close(e.rect.h, 0.39);
        let mut e = framed();
        let r = e.rect;
        e.nudge(1, 0, true);
        assert_close(e.rect.w, r.w + 0.01);
        assert_close(e.rect.x, r.x);
        assert_close(e.rect.y, r.y);
        assert!((aspect(&e) - FA).abs() < 1e-6);
        e.nudge(0, -1, true);
        assert_close(e.rect.h, (r.w + 0.01) * r.h / r.w - 0.01);
        assert!((aspect(&e) - FA).abs() < 1e-6);
        let mut e = framed();
        e.nudge(0, 1, true);
        assert_close(e.rect.h, r.h + 0.01);
        assert!((aspect(&e) - FA).abs() < 1e-6);
    }

    #[test]
    fn free_shift_arrows_at_the_border_keep_the_anchor() {
        let mut e = edit(1.5, Shape::Free, rect(0.6, 0.6, 0.4, 0.4));
        e.nudge(1, 0, true);
        e.nudge(0, 1, true);
        assert_close(e.rect.x, 0.6);
        assert_close(e.rect.y, 0.6);
        assert_close(e.rect.w, 0.4);
        assert_close(e.rect.h, 0.4);
    }

    #[test]
    fn a_minimum_size_frame_area_reopens_as_frame_for_all_turns() {
        for (pa, fa) in [(1.0, 1.0), (1.5, FA), (0.75, 9.0 / 16.0)] {
            for turn in [Quarter::None, Quarter::Cw90, Quarter::Cw180, Quarter::Cw270] {
                for size in [0.0, 0.0013, 0.0057, 0.0211] {
                    let mut e = CropEdit {
                        rect: rect(0.3 + size, 0.3, 0.1, 0.1),
                        shape: Shape::Frame,
                        picture_aspect: pa,
                        frame_aspect: fa,
                    };
                    // Shrink to the minimum size, locked, then save and reopen.
                    let (x, y) = Grip::SE.position(e.rect);
                    let d = e.press(x, y, 0.001);
                    e.drag(&d, 0.0, 0.0, NONE);
                    let stored = e.to_area(turn);
                    let reopened = CropEdit::open(Some(shown_rect(stored, turn)), pa, fa);
                    assert_eq!(reopened.shape, Shape::Frame, "{pa} {turn:?} {size}");
                }
            }
        }
    }

    #[test]
    fn a_click_outside_without_movement_keeps_the_rect() {
        let mut e = free();
        let before = e.rect;
        let d = e.press(0.05, 0.05, 0.02);
        assert_eq!(d.grip, Grip::Outside);
        e.drag(&d, 0.05, 0.05, NONE);
        e.drag(&d, 0.051, 0.052, NONE);
        assert_eq!(e.rect, before);
        e.drag(&d, 0.2, 0.2, NONE);
        assert_ne!(e.rect, before);
    }

    #[test]
    fn releasing_alt_mid_drag_returns_at_once() {
        let mut e = free();
        let (x, y) = Grip::SE.position(e.rect);
        let d = e.press(x, y, 0.001);
        e.drag(&d, x + 0.05, y + 0.05, NONE);
        let plain = e.rect;
        e.drag(&d, x + 0.05, y + 0.05, ALT);
        assert_ne!(e.rect, plain);
        assert_close(e.rect.cx(), 0.5);
        e.drag(&d, x + 0.05, y + 0.05, NONE);
        assert_eq!(e.rect, plain);
    }

    #[test]
    fn shift_arrows_clamp_to_the_picture_and_min() {
        let mut e = framed();
        for _ in 0..200 {
            e.nudge(1, 0, true);
        }
        assert_inside(e.rect);
        assert!((aspect(&e) - FA).abs() < 1e-6);
        for _ in 0..200 {
            e.nudge(-1, 0, true);
        }
        assert_inside(e.rect);
        assert!((aspect(&e) - FA).abs() < 1e-6);
        let mut e = free();
        for _ in 0..200 {
            e.nudge(0, 1, true);
        }
        assert_inside(e.rect);
        for _ in 0..200 {
            e.nudge(1, 0, true);
        }
        assert_inside(e.rect);
    }

    #[test]
    fn set_shape_frame_keeps_centre_and_area_when_it_fits() {
        let mut e = edit(1.5, Shape::Free, rect(0.4, 0.4, 0.2, 0.2));
        let (cx, cy) = (e.rect.cx(), e.rect.cy());
        let area = e.rect.w * e.rect.h;
        e.set_shape(Shape::Frame);
        assert_eq!(e.shape, Shape::Frame);
        assert!((aspect(&e) - FA).abs() < 1e-6);
        assert_close(e.rect.cx(), cx);
        assert_close(e.rect.cy(), cy);
        assert_close(e.rect.w * e.rect.h, area);
    }

    #[test]
    fn set_shape_frame_fits_inside_by_shrinking_then_sliding() {
        let mut e = edit(1.5, Shape::Free, rect(0.0, 0.0, 1.0, 1.0));
        e.set_shape(Shape::Frame);
        assert!((aspect(&e) - FA).abs() < 1e-6);
        assert_inside(e.rect);
        // Near a corner: slides instead of leaving the picture.
        let mut e = edit(1.5, Shape::Free, rect(0.8, 0.8, 0.2, 0.2));
        e.set_shape(Shape::Frame);
        assert!((aspect(&e) - FA).abs() < 1e-6);
        assert_inside(e.rect);
        // Free just flips the shape.
        let r = e.rect;
        e.set_shape(Shape::Free);
        assert_eq!((e.shape, e.rect), (Shape::Free, r));
    }

    #[test]
    fn whole_photo_per_shape_and_picture() {
        let mut e = edit(1.5, Shape::Frame, rect(0.1, 0.1, 0.2, 0.2));
        e.whole_photo();
        assert_close(e.rect.w, 1.0);
        assert_close(e.rect.h, 1.5 / FA);
        assert_close(e.rect.y, (1.0 - 1.5 / FA) / 2.0);
        assert!((aspect(&e) - FA).abs() < 1e-9);
        // A wide picture is cut at the sides.
        let mut e = edit(3.0, Shape::Frame, rect(0.1, 0.1, 0.2, 0.2));
        e.whole_photo();
        assert_close(e.rect.h, 1.0);
        assert_close(e.rect.w, FA / 3.0);
        assert_close(e.rect.x, (1.0 - FA / 3.0) / 2.0);
        // A portrait picture.
        let mut e = edit(0.75, Shape::Frame, rect(0.1, 0.1, 0.2, 0.2));
        e.whole_photo();
        assert_close(e.rect.w, 1.0);
        assert!((aspect(&e) - FA).abs() < 1e-9);
        assert_inside(e.rect);
        // Free: everything.
        let mut e = edit(0.75, Shape::Free, rect(0.1, 0.1, 0.2, 0.2));
        e.whole_photo();
        assert_eq!(e.rect, rect(0.0, 0.0, 1.0, 1.0));
    }

    #[test]
    fn whole_photo_matches_the_core_helper() {
        let area = CropArea::largest_of_aspect(1.5, 1.0, FA);
        let mut e = edit(1.5, Shape::Frame, rect(0.1, 0.1, 0.2, 0.2));
        e.whole_photo();
        let stored = e.to_area(Quarter::None);
        assert!(stored.x.abs_diff(area.x) <= 1);
        assert!(stored.width.abs_diff(area.width) <= 1);
        assert!(stored.height.abs_diff(area.height) <= 1);
    }

    #[test]
    fn open_decides_shape_and_rect() {
        let e = CropEdit::open(None, 1.5, FA);
        assert_eq!(e.shape, Shape::Frame);
        assert!((aspect(&e) - FA).abs() < 1e-9);
        // A stored frame-shaped area.
        let h = 0.5;
        let framed = rect(0.1, 0.2, h * FA / 1.5, h);
        let e = CropEdit::open(Some(framed), 1.5, FA);
        assert_eq!((e.shape, e.rect), (Shape::Frame, framed));
        // Within 0.5 %.
        let near = rect(0.1, 0.2, h * FA / 1.5 * 1.004, h);
        assert_eq!(CropEdit::open(Some(near), 1.5, FA).shape, Shape::Frame);
        // Beyond 0.5 %.
        let off = rect(0.1, 0.2, h * FA / 1.5 * 1.01, h);
        assert_eq!(CropEdit::open(Some(off), 1.5, FA).shape, Shape::Free);
        let sq = rect(0.1, 0.1, 0.3, 0.3);
        assert_eq!(CropEdit::open(Some(sq), 1.5, FA).shape, Shape::Free);
    }

    #[test]
    fn shown_rect_and_to_area_round_trip_for_all_turns() {
        let area = CropArea {
            x: 1234,
            y: 567,
            width: 4321,
            height: 2468,
        };
        for turn in [Quarter::None, Quarter::Cw90, Quarter::Cw180, Quarter::Cw270] {
            let shown = shown_rect(area, turn);
            assert_inside(shown);
            let e = edit(1.5, Shape::Free, shown);
            assert_eq!(e.to_area(turn), area, "{turn:?}");
        }
        // A turn by 90 swaps the sides.
        let shown = shown_rect(area, Quarter::Cw90);
        assert_close(shown.w, 0.2468);
        assert_close(shown.h, 0.4321);
    }

    #[test]
    fn frame_labels() {
        assert_eq!(frame_label(Aspect::Landscape16x9), "16:9");
        assert_eq!(frame_label(Aspect::Portrait9x16), "9:16");
    }

    fn grip_strategy() -> impl Strategy<Value = Grip> {
        prop::sample::select(vec![
            Grip::Body,
            Grip::N,
            Grip::NE,
            Grip::E,
            Grip::SE,
            Grip::S,
            Grip::SW,
            Grip::W,
            Grip::NW,
            Grip::Outside,
        ])
    }

    proptest! {
        #[test]
        fn random_drags_stay_inside_and_above_min(
            pa in 0.3_f64..4.0,
            fa in 0.5_f64..2.0,
            frame in any::<bool>(),
            grip in grip_strategy(),
            start in (0.0_f64..1.0, 0.0_f64..1.0),
            moves in prop::collection::vec(
                (-0.5_f64..1.5, -0.5_f64..1.5, any::<bool>(), any::<bool>()), 1..8),
            (rx, ry) in (0.0_f64..0.6, 0.0_f64..0.6),
            (rw, rh) in (0.05_f64..0.4, 0.05_f64..0.4),
        ) {
            let mut e = CropEdit {
                rect: rect(rx, ry, rw, rh),
                shape: if frame { Shape::Frame } else { Shape::Free },
                picture_aspect: pa,
                frame_aspect: fa,
            };
            if frame {
                e.set_shape(Shape::Frame);
            }
            // Press on the grip under test, or at a random point.
            let (px, py) = if grip == Grip::Outside || grip == Grip::Body {
                start
            } else {
                grip.position(e.rect)
            };
            let d = e.press(px, py, 0.001);
            for (x, y, shift, alt) in moves {
                e.drag(&d, x, y, Modifiers { shift, alt });
                let r = e.rect;
                prop_assert!(r.x >= -1e-9 && r.y >= -1e-9, "{r:?}");
                prop_assert!(r.right() <= 1.0 + 1e-9 && r.bottom() <= 1.0 + 1e-9, "{r:?}");
                prop_assert!(r.w >= MIN - 1e-9 && r.h >= MIN - 1e-9, "{r:?}");
            }
        }

        #[test]
        fn locked_drags_keep_the_aspect(
            pa in 0.5_f64..3.0,
            fa in 0.6_f64..1.9,
            grip in prop::sample::select(HANDLES.iter().copied().chain([Grip::Outside]).collect::<Vec<_>>()),
            start in (0.0_f64..1.0, 0.0_f64..1.0),
            moves in prop::collection::vec(
                (-0.5_f64..1.5, -0.5_f64..1.5, any::<bool>()), 1..8),
        ) {
            let mut e = CropEdit {
                rect: rect(0.2, 0.2, 0.3, 0.3),
                shape: Shape::Frame,
                picture_aspect: pa,
                frame_aspect: fa,
            };
            e.set_shape(Shape::Frame);
            let (x, y) = if grip == Grip::Outside { start } else { grip.position(e.rect) };
            let d = e.press(x, y, 0.001);
            for (mx, my, alt) in moves {
                e.drag(&d, mx, my, Modifiers { shift: false, alt });
                prop_assert!((aspect(&e) - fa).abs() < 1e-6, "{} vs {fa}", aspect(&e));
            }
        }

        #[test]
        fn free_shift_drags_keep_the_press_aspect(
            pa in 0.5_f64..3.0,
            (rw, rh) in (0.1_f64..0.4, 0.1_f64..0.4),
            grip in prop::sample::select(HANDLES.iter().copied().chain([Grip::Outside]).collect::<Vec<_>>()),
            start in (0.0_f64..1.0, 0.0_f64..1.0),
            moves in prop::collection::vec(
                (-0.5_f64..1.5, -0.5_f64..1.5, any::<bool>()), 1..8),
        ) {
            let mut e = CropEdit {
                rect: rect(0.2, 0.2, rw, rh),
                shape: Shape::Free,
                picture_aspect: pa,
                frame_aspect: FA,
            };
            let before = aspect(&e);
            let (x, y) = if grip == Grip::Outside { start } else { grip.position(e.rect) };
            let d = e.press(x, y, 0.001);
            for (mx, my, alt) in moves {
                e.drag(&d, mx, my, Modifiers { shift: true, alt });
                if d.grip != Grip::Body {
                    prop_assert!((aspect(&e) - before).abs() < 1e-6, "{} vs {before}", aspect(&e));
                }
            }
        }

        #[test]
        fn nudges_stay_inside(
            keys in prop::collection::vec((-1_i32..=1, -1_i32..=1, any::<bool>()), 1..60),
            frame in any::<bool>(),
        ) {
            let mut e = free();
            if frame {
                e.set_shape(Shape::Frame);
            }
            for (dx, dy, shift) in keys {
                e.nudge(dx, dy, shift);
                let r = e.rect;
                prop_assert!(r.x >= -1e-9 && r.y >= -1e-9, "{r:?}");
                prop_assert!(r.right() <= 1.0 + 1e-9 && r.bottom() <= 1.0 + 1e-9, "{r:?}");
                prop_assert!(r.w >= MIN - 1e-9 && r.h >= MIN - 1e-9, "{r:?}");
            }
        }
    }
}
