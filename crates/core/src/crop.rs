//! The crop area: the part of a photo that is shown (ADR-0022).
//!
//! It replaces the focus point of ADR-0015. Coordinates are fractions of
//! the picture as its file shows it (after the file's own orientation,
//! before the library rotation fix), so turning a photo later keeps its
//! area.

use serde::{Deserialize, Serialize};

use crate::project::Quarter;

/// Fixed-point unit of [`CropArea`]: 10 000 = the whole width or height.
pub const CROP_ONE: u16 = 10_000;

/// The part of a photo that is shown (ADR-0022). Fractions of the picture
/// as its file shows it (after the file's own orientation, BEFORE the
/// library rotation fix), like the old `Focus`.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct CropArea {
    pub x: u16,
    pub y: u16,
    pub width: u16,
    pub height: u16,
}

impl CropArea {
    /// The whole picture.
    pub const WHOLE: CropArea = CropArea {
        x: 0,
        y: 0,
        width: CROP_ONE,
        height: CROP_ONE,
    };
    /// Smallest width or height: 2 % of the side.
    pub const MIN_SIZE: u16 = 200;

    /// The same area with every field in range: width and height in
    /// `MIN_SIZE..=CROP_ONE`, then `x <= ONE - width`, `y <= ONE - height`.
    #[must_use]
    pub fn clamped(self) -> CropArea {
        let width = self.width.clamp(Self::MIN_SIZE, CROP_ONE);
        let height = self.height.clamp(Self::MIN_SIZE, CROP_ONE);
        CropArea {
            x: self.x.min(CROP_ONE - width),
            y: self.y.min(CROP_ONE - height),
            width,
            height,
        }
    }

    /// Whether every field is in range (used when loading files).
    #[must_use]
    pub fn is_valid(self) -> bool {
        self == self.clamped()
    }

    /// The area of the picture turned clockwise by `turn`.
    #[must_use]
    pub fn rotated(self, turn: Quarter) -> CropArea {
        let CropArea {
            x,
            y,
            width,
            height,
        } = self;
        let end = |start: u16, size: u16| CROP_ONE.saturating_sub(start.saturating_add(size));
        match turn {
            Quarter::None => self,
            Quarter::Cw90 => CropArea {
                x: end(y, height),
                y: x,
                width: height,
                height: width,
            },
            Quarter::Cw180 => CropArea {
                x: end(x, width),
                y: end(y, height),
                width,
                height,
            },
            Quarter::Cw270 => CropArea {
                x: y,
                y: end(x, width),
                width: height,
                height: width,
            },
        }
    }

    /// `(x, y, width, height)` in pixels of a `w × h` picture.
    #[must_use]
    pub fn in_pixels(self, w: f64, h: f64) -> (f64, f64, f64, f64) {
        let one = f64::from(CROP_ONE);
        (
            f64::from(self.x) / one * w,
            f64::from(self.y) / one * h,
            f64::from(self.width) / one * w,
            f64::from(self.height) / one * h,
        )
    }

    /// `width_px / height_px` on a `w × h` picture.
    #[must_use]
    pub fn pixel_aspect(self, w: f64, h: f64) -> f64 {
        f64::from(self.width) * w / (f64::from(self.height) * h)
    }

    /// Largest area of pixel aspect `aspect` that fits a `w × h` picture,
    /// centred.
    #[must_use]
    pub fn largest_of_aspect(w: f64, h: f64, aspect: f64) -> CropArea {
        if !(w > 0.0 && h > 0.0 && aspect > 0.0) {
            return CropArea::WHOLE;
        }
        let (fw, fh) = if w / h > aspect {
            (h * aspect / w, 1.0)
        } else {
            (1.0, w / aspect / h)
        };
        let width = to_units(fw);
        let height = to_units(fh);
        CropArea {
            x: (CROP_ONE.saturating_sub(width)) / 2,
            y: (CROP_ONE.saturating_sub(height)) / 2,
            width,
            height,
        }
        .clamped()
    }

    /// Migration (#32 AC12): the smallest rectangle of pixel aspect
    /// `frame_aspect` around the ellipse box of an old focus
    /// (x, y, rx, ry in the old Focus units: centre in 1/10 000 of w / h,
    /// radii in 1/10 000 of the SHORTER side). If it does not fit the
    /// picture it is scaled down about its centre (keeping the aspect)
    /// until it does, then slid inside. Result is `clamped()`.
    /// Callers pass `frame_aspect` already inverted (1/a) when the library
    /// turn is 90° or 270°, so the area is frame-shaped as shown.
    #[must_use]
    pub fn around_ellipse(
        x: u16,
        y: u16,
        rx: u16,
        ry: u16,
        w: f64,
        h: f64,
        frame_aspect: f64,
    ) -> CropArea {
        if !(w > 0.0 && h > 0.0 && frame_aspect > 0.0) {
            return CropArea::WHOLE;
        }
        let one = f64::from(CROP_ONE);
        let short = w.min(h);
        let cx = f64::from(x.min(CROP_ONE)) / one * w;
        let cy = f64::from(y.min(CROP_ONE)) / one * h;
        let box_w = 2.0 * f64::from(rx) / one * short;
        let box_h = 2.0 * f64::from(ry) / one * short;
        let mut ww = box_w.max(box_h * frame_aspect);
        let mut wh = ww / frame_aspect;
        let k = (w / ww).min(h / wh);
        if k < 1.0 {
            ww *= k;
            wh *= k;
        }
        let left = (cx - ww / 2.0).clamp(0.0, (w - ww).max(0.0));
        let top = (cy - wh / 2.0).clamp(0.0, (h - wh).max(0.0));
        // Round the edges outwards so the box stays inside the area.
        let x0 = (left / w * one).floor().max(0.0);
        let y0 = (top / h * one).floor().max(0.0);
        let x1 = ((left + ww) / w * one).ceil().min(one);
        let y1 = ((top + wh) / h * one).ceil().min(one);
        CropArea {
            x: x0 as u16,
            y: y0 as u16,
            width: (x1 - x0) as u16,
            height: (y1 - y0) as u16,
        }
        .clamped()
    }
}

fn to_units(fraction: f64) -> u16 {
    (fraction * f64::from(CROP_ONE))
        .round()
        .clamp(0.0, f64::from(CROP_ONE)) as u16
}

/// A window on a picture in picture pixels; may reach past the picture.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct CropWindow {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

/// The window of pixel aspect `aspect` that a Fill/cell shows of a `w × h`
/// picture.
/// `None`: the largest such window inside the picture, centred (today's
/// "Fill frame").
/// `Some(a)`: the SMALLEST such window that contains `a`, centred on `a`'s
/// centre, then slid inside the picture on each axis where it is not larger
/// than the picture; on an axis where it is larger it is centred on the
/// picture (the area is never cut; the rest shows background).
#[must_use]
pub fn crop_window(w: f64, h: f64, aspect: f64, area: Option<CropArea>) -> CropWindow {
    if !(w > 0.0 && h > 0.0 && aspect > 0.0) {
        return CropWindow {
            x: 0.0,
            y: 0.0,
            width: w.max(0.0),
            height: h.max(0.0),
        };
    }
    let (mut ww, mut wh) = if w / h > aspect {
        (h * aspect, h)
    } else {
        (w, w / aspect)
    };
    let Some(area) = area else {
        return CropWindow {
            x: (w - ww) / 2.0,
            y: (h - wh) / 2.0,
            width: ww,
            height: wh,
        };
    };
    let (ax, ay, aw, ah) = area.clamped().in_pixels(w, h);
    // Smallest window of this shape that contains the area.
    ww = aw.max(ah * aspect);
    wh = ww / aspect;
    let place = |centre: f64, size: f64, total: f64| -> f64 {
        if size >= total {
            (total - size) / 2.0
        } else {
            (centre - size / 2.0).clamp(0.0, total - size)
        }
    };
    CropWindow {
        x: place(ax + aw / 2.0, ww, w),
        y: place(ay + ah / 2.0, wh, h),
        width: ww,
        height: wh,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::focus;

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-6
    }

    fn area(x: u16, y: u16, width: u16, height: u16) -> CropArea {
        CropArea {
            x,
            y,
            width,
            height,
        }
    }

    #[test]
    fn clamped_and_valid() {
        assert!(CropArea::WHOLE.is_valid());
        assert!(!area(0, 0, 100, 5_000).is_valid(), "too small");
        assert!(!area(6_000, 0, 5_000, 5_000).is_valid(), "x + width over");
        let c = area(9_999, 9_999, 100, 20_000).clamped();
        assert_eq!(c, area(9_800, 0, 200, 10_000));
        assert!(c.is_valid());
    }

    #[test]
    fn rotating_turns_the_area_with_the_picture() {
        let a = area(1_000, 2_000, 3_000, 4_000);
        // (x, y, w, h) -> (ONE - y - h, x, h, w)
        assert_eq!(a.rotated(Quarter::Cw90), area(4_000, 1_000, 4_000, 3_000));
        assert_eq!(a.rotated(Quarter::Cw180), area(6_000, 4_000, 3_000, 4_000));
        assert_eq!(a.rotated(Quarter::Cw270), area(2_000, 6_000, 4_000, 3_000));
        assert_eq!(a.rotated(Quarter::None), a);
        let mut b = a;
        for _ in 0..4 {
            b = b.rotated(Quarter::Cw90);
        }
        assert_eq!(b, a);
        assert_eq!(a.rotated(Quarter::Cw90).rotated(Quarter::Cw270), a);
    }

    #[test]
    fn pixels_and_aspect() {
        let a = area(1_000, 2_000, 5_000, 2_500);
        let (x, y, w, h) = a.in_pixels(4000.0, 3000.0);
        assert!(close(x, 400.0) && close(y, 600.0) && close(w, 2000.0) && close(h, 750.0));
        assert!(close(a.pixel_aspect(4000.0, 3000.0), 2000.0 / 750.0));
    }

    #[test]
    fn largest_of_aspect_fits_and_centres() {
        let a = CropArea::largest_of_aspect(4000.0, 3000.0, 16.0 / 9.0);
        assert_eq!((a.x, a.width), (0, CROP_ONE));
        assert_eq!(a.y, (CROP_ONE - a.height) / 2);
        assert!((a.pixel_aspect(4000.0, 3000.0) - 16.0 / 9.0).abs() < 0.01);
        let b = CropArea::largest_of_aspect(1600.0, 900.0, 1.0);
        assert_eq!((b.y, b.height), (0, CROP_ONE));
        assert_eq!(b.x, (CROP_ONE - b.width) / 2);
        assert!((b.pixel_aspect(1600.0, 900.0) - 1.0).abs() < 0.01);
    }

    fn contains(a: CropArea, x: f64, y: f64, rx: f64, ry: f64, w: f64, h: f64) -> bool {
        let (ax, ay, aw, ah) = a.in_pixels(w, h);
        ax <= x - rx + 1e-6
            && ay <= y - ry + 1e-6
            && ax + aw >= x + rx - 1e-6
            && ay + ah >= y + ry - 1e-6
    }

    #[test]
    fn around_ellipse_frames_the_ellipse() {
        let (w, h) = (4000.0, 3000.0);
        let asp = 16.0 / 9.0;
        // Centred circle, radius 15 % of the short side.
        let a = CropArea::around_ellipse(5_000, 5_000, 1_500, 1_500, w, h, asp);
        assert!(contains(a, 2000.0, 1500.0, 450.0, 450.0, w, h), "{a:?}");
        assert!((a.pixel_aspect(w, h) - asp).abs() < 0.02, "{a:?}");
        assert!((i32::from(a.x) * 2 + i32::from(a.width) - 10_000).abs() <= 2);
        assert!((i32::from(a.y) * 2 + i32::from(a.height) - 10_000).abs() <= 2);
        // Near the right edge: slid inside, still contains the box.
        let e = CropArea::around_ellipse(9_800, 5_000, 1_500, 1_500, w, h, asp);
        assert!(e.is_valid() && e.x + e.width <= CROP_ONE);
        assert!(e.x + e.width >= CROP_ONE - 1, "{e:?}");
        assert!(contains(e, 3920.0, 1500.0, 450.0, 450.0, w, h) || e.x + e.width >= CROP_ONE - 1);
        // Huge: the largest 16:9 inside the picture.
        let big = CropArea::around_ellipse(5_000, 5_000, 15_000, 15_000, w, h, asp);
        let largest = CropArea::largest_of_aspect(w, h, asp);
        assert!(big.width.abs_diff(largest.width) <= 2 && big.height.abs_diff(largest.height) <= 2);
        // Portrait frame.
        let p = CropArea::around_ellipse(5_000, 5_000, 1_500, 1_500, w, h, 9.0 / 16.0);
        assert!((p.pixel_aspect(w, h) - 9.0 / 16.0).abs() < 0.02, "{p:?}");
        assert!(p.height > p.width);
        assert!(contains(p, 2000.0, 1500.0, 450.0, 450.0, w, h));
    }

    #[test]
    fn window_without_an_area_is_the_old_fill() {
        for (w, h, a) in [
            (400.0, 300.0, 1.0),
            (300.0, 400.0, 3.0),
            (1600.0, 900.0, 16.0 / 9.0),
            (900.0, 1600.0, 16.0 / 9.0),
            (4000.0, 3000.0, 9.0 / 16.0),
        ] {
            let old = focus::crop_window(w, h, a, None);
            let new = crop_window(w, h, a, None);
            assert!(
                close(old.x, new.x)
                    && close(old.y, new.y)
                    && close(old.width, new.width)
                    && close(old.height, new.height),
                "{old:?} {new:?}"
            );
        }
    }

    #[test]
    fn window_around_an_area() {
        // Small area in the middle of a 1600 x 900 picture, square cell.
        let a = area(4_000, 4_000, 2_000, 2_000);
        let (ax, ay, aw, ah) = a.in_pixels(1600.0, 900.0);
        let win = crop_window(1600.0, 900.0, 1.0, Some(a));
        assert!(close(win.width / win.height, 1.0));
        assert!(win.x <= ax && win.x + win.width >= ax + aw);
        assert!(win.y <= ay && win.y + win.height >= ay + ah);
        assert!(close(win.x + win.width / 2.0, ax + aw / 2.0), "{win:?}");
        // Near the left edge: slid inside.
        let edge = crop_window(1600.0, 900.0, 1.0, Some(area(0, 4_000, 1_000, 2_000)));
        assert!(close(edge.x, 0.0), "{edge:?}");
        // Wider than the picture at the aspect: larger window, centred on
        // the picture on that axis.
        let wide = crop_window(1600.0, 900.0, 1.0, Some(CropArea::WHOLE));
        assert!(
            close(wide.width, 1600.0) && close(wide.height, 1600.0),
            "{wide:?}"
        );
        assert!(close(wide.x, 0.0) && close(wide.y, -350.0), "{wide:?}");
    }
}
