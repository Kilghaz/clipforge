//! Focus points: the part of a picture that should stay visible when it is
//! cropped into a collage cell or a filled frame (ADR-0015).
//!
//! A focus is stored in the library per photo and copied into projects
//! with the media reference. Coordinates are fractions of the picture as
//! its file shows it (after the file's own orientation, before the user's
//! rotation fix), so turning a photo later keeps its focus.

use serde::{Deserialize, Serialize};

use crate::project::Quarter;

/// Fixed-point unit of [`Focus`]: 10 000 = the whole width, height or
/// shorter side.
pub const FOCUS_ONE: u16 = 10_000;

/// The important point of a picture and an ellipse around it.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Focus {
    /// Centre as a fraction of the picture width, in 1/10 000.
    pub x: u16,
    /// Centre as a fraction of the picture height, in 1/10 000.
    pub y: u16,
    /// Horizontal radius of the ellipse as a fraction of the picture's
    /// shorter side, in 1/10 000 (equal radii are a circle on screen).
    pub rx: u16,
    /// Vertical radius, same unit as `rx`.
    pub ry: u16,
}

impl Focus {
    /// Radius of a new focus: a circle half as wide as the shorter side.
    pub const DEFAULT_RADIUS: u16 = 2_500;
    /// Smallest radius (2 % of the shorter side).
    pub const MIN_RADIUS: u16 = 200;
    /// Largest radius: one and a half shorter sides, enough to mark the
    /// whole width of a 3:1 panorama.
    pub const MAX_RADIUS: u16 = 15_000;

    /// A circle of the default size around `(x, y)` (1/10 000 units).
    #[must_use]
    pub fn at(x: u16, y: u16) -> Focus {
        Focus {
            x,
            y,
            rx: Self::DEFAULT_RADIUS,
            ry: Self::DEFAULT_RADIUS,
        }
        .clamped()
    }

    /// The same focus with every field in range.
    #[must_use]
    pub fn clamped(self) -> Focus {
        Focus {
            x: self.x.min(FOCUS_ONE),
            y: self.y.min(FOCUS_ONE),
            rx: self.rx.clamp(Self::MIN_RADIUS, Self::MAX_RADIUS),
            ry: self.ry.clamp(Self::MIN_RADIUS, Self::MAX_RADIUS),
        }
    }

    /// Whether every field is in range (used when loading files).
    #[must_use]
    pub fn is_valid(self) -> bool {
        self == self.clamped()
    }

    /// The focus of the picture turned clockwise by `turn`.
    #[must_use]
    pub fn rotated(self, turn: Quarter) -> Focus {
        let (x, y) = (self.x.min(FOCUS_ONE), self.y.min(FOCUS_ONE));
        match turn {
            Quarter::None => self,
            Quarter::Cw90 => Focus {
                x: FOCUS_ONE - y,
                y: x,
                rx: self.ry,
                ry: self.rx,
            },
            Quarter::Cw180 => Focus {
                x: FOCUS_ONE - x,
                y: FOCUS_ONE - y,
                ..self
            },
            Quarter::Cw270 => Focus {
                x: y,
                y: FOCUS_ONE - x,
                rx: self.ry,
                ry: self.rx,
            },
        }
    }

    /// Centre and radii in pixels of a `w × h` picture:
    /// `(cx, cy, rx, ry)`.
    #[must_use]
    pub fn in_pixels(self, w: f64, h: f64) -> (f64, f64, f64, f64) {
        let one = f64::from(FOCUS_ONE);
        let short = w.min(h);
        (
            f64::from(self.x) / one * w,
            f64::from(self.y) / one * h,
            f64::from(self.rx) / one * short,
            f64::from(self.ry) / one * short,
        )
    }
}

/// The part of a picture shown in a cell, in picture pixels. It may reach
/// past the picture's edges when the focus area needs more room than the
/// cell's shape allows; the cell shows its background there.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct CropWindow {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

/// What to show of a `src_w × src_h` picture in a cell of `cell_aspect`
/// (width / height).
///
/// Without a focus the cell is filled and the overflow is cut evenly (as
/// "Fill frame" always did). With a focus the window is centred on the
/// focus point and slides back inside the picture where it would leave it;
/// when the focus ellipse does not fit the filled window, the window grows
/// until it does (at most until the whole picture shows), so the marked
/// area is never cut.
#[must_use]
pub fn crop_window(src_w: f64, src_h: f64, cell_aspect: f64, focus: Option<Focus>) -> CropWindow {
    if !(src_w > 0.0 && src_h > 0.0 && cell_aspect > 0.0) {
        return CropWindow {
            x: 0.0,
            y: 0.0,
            width: src_w.max(0.0),
            height: src_h.max(0.0),
        };
    }
    // The largest window of the cell's shape inside the picture.
    let (mut ww, mut wh) = if src_w / src_h > cell_aspect {
        (src_h * cell_aspect, src_h)
    } else {
        (src_w, src_w / cell_aspect)
    };
    let Some(focus) = focus else {
        return CropWindow {
            x: (src_w - ww) / 2.0,
            y: (src_h - wh) / 2.0,
            width: ww,
            height: wh,
        };
    };
    let (cx, cy, rx, ry) = focus.clamped().in_pixels(src_w, src_h);
    // Grow the window (keeping its shape) until the ellipse's box fits;
    // never beyond showing the whole picture.
    let need = (2.0 * rx / ww).max(2.0 * ry / wh);
    let whole = (src_w / ww).max(src_h / wh);
    let k = need.clamp(1.0, whole);
    ww *= k;
    wh *= k;
    let place = |c: f64, size: f64, total: f64| -> f64 {
        if size >= total {
            // Wider than the picture: centred, background on both sides.
            (total - size) / 2.0
        } else {
            (c - size / 2.0).clamp(0.0, total - size)
        }
    };
    CropWindow {
        x: place(cx, ww, src_w),
        y: place(cy, wh, src_h),
        width: ww,
        height: wh,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-6
    }

    #[test]
    fn without_a_focus_the_cell_is_filled_and_cut_evenly() {
        // 4:3 picture into a square: 300 × 300 window in the middle.
        let w = crop_window(400.0, 300.0, 1.0, None);
        assert!(close(w.width, 300.0) && close(w.height, 300.0));
        assert!(close(w.x, 50.0) && close(w.y, 0.0));
        // Portrait into a wide cell.
        let w = crop_window(300.0, 400.0, 3.0, None);
        assert!(close(w.width, 300.0) && close(w.height, 100.0));
        assert!(close(w.y, 150.0));
    }

    #[test]
    fn the_window_follows_the_focus_and_stays_inside_the_picture() {
        // A face at the far left of a wide photo, into a square cell.
        let face = Focus {
            x: 1_000,
            y: 5_000,
            rx: 1_000,
            ry: 1_000,
        };
        let w = crop_window(1600.0, 900.0, 1.0, Some(face));
        assert!(close(w.width, 900.0), "still filled: {w:?}");
        assert!(close(w.x, 0.0), "slides back to the edge: {w:?}");
        // In the middle-right: centred on the point.
        let right = Focus { x: 6_000, ..face };
        let w = crop_window(1600.0, 900.0, 1.0, Some(right));
        assert!(close(w.x + w.width / 2.0, 960.0), "{w:?}");
    }

    #[test]
    fn a_large_focus_area_widens_the_window_up_to_the_whole_picture() {
        // Ellipse 60 % of the height tall in a 16:9 picture, into a very
        // wide cell (4:1) whose filled window is only 400 px tall.
        let f = Focus {
            x: 5_000,
            y: 5_000,
            rx: 1_000,
            ry: 3_000,
        };
        let w = crop_window(1600.0, 900.0, 4.0, Some(f));
        let (_, cy, _, ry) = f.in_pixels(1600.0, 900.0);
        assert!(
            w.y <= cy - ry + 1e-6 && w.y + w.height >= cy + ry - 1e-6,
            "{w:?}"
        );
        assert!(close(w.width / w.height, 4.0), "keeps the cell's shape");
        // A focus bigger than the picture: the whole picture, centred.
        let huge = Focus {
            rx: Focus::MAX_RADIUS,
            ry: Focus::MAX_RADIUS,
            ..f
        };
        let w = crop_window(1600.0, 900.0, 1.0, Some(huge));
        assert!(close(w.width, 1600.0) && close(w.height, 1600.0), "{w:?}");
        assert!(close(w.x, 0.0) && close(w.y, -350.0), "{w:?}");
    }

    #[test]
    fn rotating_moves_the_point_with_the_picture_and_four_turns_are_none() {
        let f = Focus {
            x: 2_000,
            y: 3_000,
            rx: 1_000,
            ry: 4_000,
        };
        // Clockwise: the top-left area ends up top-right.
        let r = f.rotated(Quarter::Cw90);
        assert_eq!((r.x, r.y, r.rx, r.ry), (7_000, 2_000, 4_000, 1_000));
        assert_eq!(f.rotated(Quarter::Cw180).x, 8_000);
        let mut g = f;
        for _ in 0..4 {
            g = g.rotated(Quarter::Cw90);
        }
        assert_eq!(g, f);
        assert_eq!(f.rotated(Quarter::Cw90).rotated(Quarter::Cw270), f);
    }

    #[test]
    fn defaults_and_clamping() {
        let f = Focus::at(20_000, 5_000);
        assert_eq!(f.x, FOCUS_ONE);
        assert_eq!(f.rx, Focus::DEFAULT_RADIUS);
        assert!(f.is_valid());
        let bad = Focus {
            x: 1,
            y: 1,
            rx: 0,
            ry: u16::MAX,
        };
        assert!(!bad.is_valid());
        assert!(bad.clamped().is_valid());
        // Degenerate sizes never panic or divide by zero.
        let w = crop_window(0.0, 10.0, 1.0, Some(f));
        assert!(w.width.is_finite());
    }
}
