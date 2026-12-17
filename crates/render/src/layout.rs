//! Placing a picture into a frame or a collage cell.

use clipforge_core::CropArea;
use clipforge_core::Fit;
use clipforge_core::Transform;
use clipforge_core::collage::CellRect;
use clipforge_core::crop::crop_window as area_window;
use clipforge_core::focus::{Focus, crop_window};
use clipforge_core::transform::{Area, Placement, with_camera};

use crate::draw::RectF;

/// Integer rectangle in frame pixels. `x`/`y` may be negative for `Cover`.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct Rect {
    pub x: i64,
    pub y: i64,
    pub width: u32,
    pub height: u32,
}

/// Where a `src_w × src_h` picture goes in a `frame_w × frame_h` frame.
/// `Contain` letterboxes/pillarboxes; `Cover` fills and overflows evenly.
#[must_use]
pub fn place(src_w: u32, src_h: u32, frame_w: u32, frame_h: u32, fit: Fit) -> Rect {
    if src_w == 0 || src_h == 0 || frame_w == 0 || frame_h == 0 {
        return Rect {
            x: 0,
            y: 0,
            width: 0,
            height: 0,
        };
    }
    let sx = f64::from(frame_w) / f64::from(src_w);
    let sy = f64::from(frame_h) / f64::from(src_h);
    let scale = match fit {
        Fit::Contain => sx.min(sy),
        Fit::Cover => sx.max(sy),
    };
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let mut width = (f64::from(src_w) * scale).round().max(1.0) as u32;
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let mut height = (f64::from(src_h) * scale).round().max(1.0) as u32;
    // Snap the fitted edge exactly to the frame to avoid 1px slivers.
    match fit {
        Fit::Contain => {
            if width > frame_w {
                width = frame_w;
            }
            if height > frame_h {
                height = frame_h;
            }
        }
        Fit::Cover => {
            if width < frame_w {
                width = frame_w;
            }
            if height < frame_h {
                height = frame_h;
            }
        }
    }
    let x = (i64::from(frame_w) - i64::from(width)) / 2;
    let y = (i64::from(frame_h) - i64::from(height)) / 2;
    Rect {
        x,
        y,
        width,
        height,
    }
}

/// Where a `src_w × src_h` picture is drawn in a `frame_w × frame_h`
/// frame: fit or fill, a fill following the picture's focus, then the Ken
/// Burns `camera` from [`clipforge_core::Motion::camera`]. Shared by both
/// compositors so they cut alike. `None` for an empty picture.
#[must_use]
pub fn picture_rect(
    src: (u32, u32),
    frame: (u32, u32),
    fit: Fit,
    focus: Option<Focus>,
    camera: (f64, f64, f64),
) -> Option<RectF> {
    let (w, h) = frame;
    let base = match (fit, focus) {
        (Fit::Cover, Some(focus)) if src.0 > 0 && src.1 > 0 && w > 0 && h > 0 => {
            let cell = CellRect {
                x: 0.0,
                y: 0.0,
                width: f64::from(w),
                height: f64::from(h),
            };
            cell_rect(src, cell, Some(focus))
        }
        _ => {
            let r = place(src.0, src.1, w, h, fit);
            if r.width == 0 || r.height == 0 {
                return None;
            }
            #[allow(clippy::cast_precision_loss)]
            RectF {
                x: r.x as f64,
                y: r.y as f64,
                width: f64::from(r.width),
                height: f64::from(r.height),
            }
        }
    };
    let (zoom, cx, cy) = camera;
    // The camera window moves by (cx, cy) of the zoomed picture; the
    // picture moves the opposite way.
    let mut target = base.zoomed(
        zoom,
        -cx * zoom * base.width,
        -cy * zoom * base.height,
        w,
        h,
    );
    if fit == Fit::Cover && focus.is_some() {
        // A focus may put the picture against an edge; the camera must not
        // pull it off that edge and show black.
        let (fw, fh) = (f64::from(w), f64::from(h));
        if target.width >= fw {
            target.x = target.x.clamp(fw - target.width, 0.0);
        }
        if target.height >= fh {
            target.y = target.y.clamp(fh - target.height, 0.0);
        }
    }
    Some(target)
}

/// Where a photo with a free transform lands (ADR-0021): the fit's
/// rectangle ([`picture_rect`] with an identity camera), the transform, then
/// the Ken Burns `camera`. `None` for an empty picture. Shared by both
/// compositors.
#[must_use]
pub fn placed_picture(
    src: (u32, u32),
    frame: (u32, u32),
    fit: Fit,
    focus: Option<Focus>,
    transform: &Transform,
    camera: (f64, f64, f64),
) -> Option<Placement> {
    let base = picture_rect(src, frame, fit, focus, (1.0, 0.0, 0.0))?;
    let base = Area {
        x: base.x,
        y: base.y,
        width: base.width,
        height: base.height,
    };
    let frame = (f64::from(frame.0), f64::from(frame.1));
    Some(with_camera(
        transform.place(base, frame),
        camera,
        base,
        frame,
    ))
}

/// Where a `src` picture is drawn so that its focus-aware crop fills
/// `cell` (frame pixels). The rectangle usually reaches past the cell;
/// drawing clips it to the cell.
#[must_use]
pub fn cell_rect(src: (u32, u32), cell: CellRect, focus: Option<Focus>) -> RectF {
    let (sw, sh) = (f64::from(src.0), f64::from(src.1));
    let window = crop_window(sw, sh, cell.aspect(), focus);
    let scale = if window.width > 0.0 {
        cell.width / window.width
    } else {
        1.0
    };
    RectF {
        x: cell.x - window.x * scale,
        y: cell.y - window.y * scale,
        width: sw * scale,
        height: sh * scale,
    }
}

/// No camera movement: zoom 1, no pan.
pub const NO_CAMERA: (f64, f64, f64) = (1.0, 0.0, 0.0);

/// The fit's rectangle for a `w × h` window in a `tw × th` target, target
/// local. The whole picture in a target of whole pixels uses the integer
/// [`place`] (bit-exact with the goldens); everything else (an area, a
/// fractional collage cell) the same maths in floats.
fn fit_rect(w: f64, h: f64, tw: f64, th: f64, fit: Fit, whole_picture: bool) -> Area {
    let integral = whole_picture
        && tw.fract() == 0.0
        && th.fract() == 0.0
        && [w, h, tw, th].iter().all(|v| *v <= f64::from(u32::MAX));
    if integral {
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let r = place(w as u32, h as u32, tw as u32, th as u32, fit);
        #[allow(clippy::cast_precision_loss)]
        return Area {
            x: r.x as f64,
            y: r.y as f64,
            width: f64::from(r.width),
            height: f64::from(r.height),
        };
    }
    let (sx, sy) = (tw / w, th / h);
    let scale = match fit {
        Fit::Contain => sx.min(sy),
        Fit::Cover => sx.max(sy),
    };
    let (width, height) = (w * scale, h * scale);
    Area {
        x: (tw - width) / 2.0,
        y: (th - height) / 2.0,
        width,
        height,
    }
}

/// Where a picture lands in `target` (the frame, or a collage cell, in
/// frame px) — ADR-0022. `src` is the picture size as shown (after all quarter
/// turns); `area` the crop area turned to that orientation; `camera` is
/// [`clipforge_core::Motion::camera`] ([`NO_CAMERA`] for none, always for
/// cells). `None` when `src` or `target` is empty.
///
/// The result's `src` is the visible part as fractions of the whole picture
/// (always inside 0..=1); where the window reaches past the picture the
/// destination is shrunk so that part stays background.
#[must_use]
pub fn frame_placement(
    src: (u32, u32),
    target: Area,
    fit: Fit,
    area: Option<CropArea>,
    transform: &Transform,
    camera: (f64, f64, f64),
) -> Option<Placement> {
    let (sw, sh) = (f64::from(src.0), f64::from(src.1));
    let (tw, th) = (target.width, target.height);
    if src.0 == 0 || src.1 == 0 || !(tw > 0.0 && th > 0.0) {
        return None;
    }
    // 1. The window of the picture that is shown, and 2. where it lands.
    let (window, base) = match (fit, area) {
        (_, None) => (
            Area {
                x: 0.0,
                y: 0.0,
                width: sw,
                height: sh,
            },
            fit_rect(sw, sh, tw, th, fit, true),
        ),
        (Fit::Contain, Some(a)) => {
            let a = a.clamped();
            let (x, y, width, height) = a.in_pixels(sw, sh);
            let window = Area {
                x,
                y,
                width,
                height,
            };
            (window, fit_rect(width, height, tw, th, fit, false))
        }
        (Fit::Cover, Some(a)) => {
            let w = area_window(sw, sh, tw / th, Some(a.clamped()));
            (
                Area {
                    x: w.x,
                    y: w.y,
                    width: w.width,
                    height: w.height,
                },
                Area {
                    x: 0.0,
                    y: 0.0,
                    width: tw,
                    height: th,
                },
            )
        }
    };
    if !(window.width > 0.0 && window.height > 0.0 && base.width > 0.0 && base.height > 0.0) {
        return None;
    }
    // 3. The free transform, 4. the camera.
    let mut p = transform.place(base, (tw, th));
    if camera != NO_CAMERA {
        p = with_camera(p, camera, base, (tw, th));
        if fit == Fit::Cover && area.is_some() && transform.is_identity() {
            if p.dst.width >= tw {
                p.dst.x = p.dst.x.clamp(tw - p.dst.width, 0.0);
            }
            if p.dst.height >= th {
                p.dst.y = p.dst.y.clamp(th - p.dst.height, 0.0);
            }
        }
    }
    // 5. `p.src` is relative to the window; make it relative to the picture.
    let (x0, y0) = (
        (window.x + p.src.x * window.width) / sw,
        (window.y + p.src.y * window.height) / sh,
    );
    let (w0, h0) = (
        p.src.width * window.width / sw,
        p.src.height * window.height / sh,
    );
    // 6. Keep inside the picture; the cut-off part of `dst` becomes background.
    let (cx0, cx1) = (x0.clamp(0.0, 1.0), (x0 + w0).clamp(0.0, 1.0));
    let (cy0, cy1) = (y0.clamp(0.0, 1.0), (y0 + h0).clamp(0.0, 1.0));
    let (cx1, cy1) = (cx1.max(cx0), cy1.max(cy0));
    let cut = |lo: f64, hi: f64, start: f64, len: f64| {
        if len > 0.0 {
            ((lo - start) / len, (start + len - hi) / len)
        } else {
            (0.0, 0.0)
        }
    };
    let (lx, rx) = cut(cx0, cx1, x0, w0);
    let (ty, by) = cut(cy0, cy1, y0, h0);
    let old = p.dst;
    let moved = |d: Area| Area {
        x: d.x + target.x,
        y: d.y + target.y,
        ..d
    };
    let src_out = Area {
        x: cx0,
        y: cy0,
        width: cx1 - cx0,
        height: cy1 - cy0,
    };
    if lx == 0.0 && rx == 0.0 && ty == 0.0 && by == 0.0 {
        // Nothing cut: `dst` is exactly what the fit and camera gave.
        return Some(Placement {
            dst: moved(old),
            src: src_out,
            rotation: p.rotation,
        });
    }
    let kept = Area {
        x: old.x + lx * old.width,
        y: old.y + ty * old.height,
        width: old.width * (1.0 - lx - rx).max(0.0),
        height: old.height * (1.0 - ty - by).max(0.0),
    };
    let dst = if p.rotation == 0.0 {
        kept
    } else {
        let (ocx, ocy) = old.centre();
        let (kcx, kcy) = kept.centre();
        let (sin, cos) = p.rotation.sin_cos();
        let (dx, dy) = (kcx - ocx, kcy - ocy);
        let (ncx, ncy) = (ocx + dx * cos - dy * sin, ocy + dx * sin + dy * cos);
        Area {
            x: ncx - kept.width / 2.0,
            y: ncy - kept.height / 2.0,
            ..kept
        }
    };
    Some(Placement {
        dst: moved(dst),
        src: src_out,
        rotation: p.rotation,
    })
}

/// The part of `p` that is on screen: `p.dst` cut to `target` (same
/// coordinates as `dst`, e.g. the frame or a collage cell), `p.src` cut by
/// the same share. Without rotation this is exact. With a rotation it is
/// conservative: `p` is returned unchanged (the part may overstate what is
/// visible, never understate it). A `dst` wholly outside `target` gives a
/// zero-size `dst` and `src`.
#[must_use]
pub fn visible_in(p: Placement, target: Area) -> Placement {
    if p.rotation != 0.0 || p.dst.width <= 0.0 || p.dst.height <= 0.0 {
        return p;
    }
    let (x0, x1) = (
        p.dst.x.max(target.x),
        (p.dst.x + p.dst.width).min(target.x + target.width),
    );
    let (y0, y1) = (
        p.dst.y.max(target.y),
        (p.dst.y + p.dst.height).min(target.y + target.height),
    );
    let (x1, y1) = (x1.max(x0), y1.max(y0));
    let (fx, fy) = ((x0 - p.dst.x) / p.dst.width, (y0 - p.dst.y) / p.dst.height);
    let (fw, fh) = ((x1 - x0) / p.dst.width, (y1 - y0) / p.dst.height);
    Placement {
        dst: Area {
            x: x0,
            y: y0,
            width: x1 - x0,
            height: y1 - y0,
        },
        src: Area {
            x: p.src.x + fx * p.src.width,
            y: p.src.y + fy * p.src.height,
            width: p.src.width * fw,
            height: p.src.height * fh,
        },
        rotation: 0.0,
    }
}

/// Output pixels per source pixel of the visible part (the larger of both
/// axes); above 1 the picture is enlarged.
#[must_use]
pub fn enlargement(src: (u32, u32), p: &Placement) -> f64 {
    let (vw, vh) = (
        p.src.width * f64::from(src.0),
        p.src.height * f64::from(src.1),
    );
    let ex = if vw > 0.0 { p.dst.width / vw } else { 0.0 };
    let ey = if vh > 0.0 { p.dst.height / vh } else { 0.0 };
    ex.max(ey)
}

#[cfg(test)]
mod tests {
    use super::*;
    use clipforge_core::Motion;

    #[test]
    fn identity_placement_equals_the_picture_rect() {
        for fit in [Fit::Contain, Fit::Cover] {
            for camera in [(1.0, 0.0, 0.0), (1.15, 0.03, -0.02)] {
                let r = picture_rect((400, 300), (960, 540), fit, None, camera).unwrap();
                let p = placed_picture(
                    (400, 300),
                    (960, 540),
                    fit,
                    None,
                    &Transform::IDENTITY,
                    camera,
                )
                .unwrap();
                assert_eq!(
                    (p.dst.x, p.dst.y, p.dst.width, p.dst.height),
                    (r.x, r.y, r.width, r.height)
                );
                assert_eq!(p.rotation, 0.0);
                assert_eq!(
                    (p.src.x, p.src.y, p.src.width, p.src.height),
                    (0.0, 0.0, 1.0, 1.0)
                );
            }
        }
        assert!(
            placed_picture(
                (0, 0),
                (960, 540),
                Fit::Contain,
                None,
                &Transform::IDENTITY,
                (1.0, 0.0, 0.0)
            )
            .is_none()
        );
    }

    #[test]
    fn without_a_focus_the_picture_rect_is_the_old_placement() {
        for fit in [Fit::Contain, Fit::Cover] {
            let r = picture_rect((4000, 3000), (1920, 1080), fit, None, (1.0, 0.0, 0.0)).unwrap();
            let p = place(4000, 3000, 1920, 1080, fit);
            assert_eq!((r.x, r.y), (p.x as f64, p.y as f64));
            assert_eq!(
                (r.width, r.height),
                (f64::from(p.width), f64::from(p.height))
            );
        }
        assert!(picture_rect((0, 10), (100, 100), Fit::Cover, None, (1.0, 0.0, 0.0)).is_none());
    }

    #[test]
    fn a_focus_moves_the_filled_picture_and_contain_ignores_it() {
        // Portrait photo, face near the top: "Fill frame" shows the top.
        let top = Focus {
            x: 5_000,
            y: 1_000,
            rx: 800,
            ry: 800,
        };
        let r = picture_rect(
            (3000, 4000),
            (1920, 1080),
            Fit::Cover,
            Some(top),
            (1.0, 0.0, 0.0),
        )
        .unwrap();
        assert!(
            (r.y - 0.0).abs() < 1e-6,
            "top edge stays at the frame: {r:?}"
        );
        assert!((r.width - 1920.0).abs() < 1e-6);
        let contain = picture_rect(
            (3000, 4000),
            (1920, 1080),
            Fit::Contain,
            Some(top),
            (1.0, 0.0, 0.0),
        );
        assert_eq!(
            contain,
            picture_rect(
                (3000, 4000),
                (1920, 1080),
                Fit::Contain,
                None,
                (1.0, 0.0, 0.0)
            )
        );
        // A pan never uncovers the frame, even from an edge.
        for i in 0..=10 {
            let cam = clipforge_core::Motion::PanDown.camera(f64::from(i) / 10.0);
            let r = picture_rect((3000, 4000), (1920, 1080), Fit::Cover, Some(top), cam).unwrap();
            assert!(r.y <= 1e-6 && r.y + r.height >= 1080.0 - 1e-6, "{i}: {r:?}");
        }
    }

    #[test]
    fn cells_are_filled_around_the_focus() {
        let cell = CellRect {
            x: 100.0,
            y: 50.0,
            width: 200.0,
            height: 400.0,
        };
        // A landscape picture in a tall cell, focus at the right edge.
        let right = Focus {
            x: 9_000,
            y: 5_000,
            rx: 500,
            ry: 500,
        };
        let r = cell_rect((1600, 900), cell, Some(right));
        assert!((r.height - 400.0).abs() < 1e-6, "{r:?}");
        assert!(
            (r.x + r.width - 300.0).abs() < 1e-6,
            "right edges meet: {r:?}"
        );
        let centred = cell_rect((1600, 900), cell, None);
        assert!((centred.x + centred.width / 2.0 - 200.0).abs() < 1e-6);
    }

    #[test]
    fn contain_letterboxes_wide_and_pillarboxes_tall() {
        // 4:3 photo into 16:9 frame: full height, bars left/right.
        let r = place(4000, 3000, 1920, 1080, Fit::Contain);
        assert_eq!(
            r,
            Rect {
                x: 240,
                y: 0,
                width: 1440,
                height: 1080
            }
        );
        // Portrait into landscape.
        let r = place(3000, 4000, 1920, 1080, Fit::Contain);
        assert_eq!((r.width, r.height, r.y), (810, 1080, 0));
        assert_eq!(r.x, (1920 - 810) / 2);
        // Ultra-wide into 16:9: full width, bars top/bottom.
        let r = place(3000, 1000, 1920, 1080, Fit::Contain);
        assert_eq!((r.width, r.height, r.x), (1920, 640, 0));
        assert_eq!(r.y, 220);
    }

    #[test]
    fn cover_fills_and_centres_overflow() {
        let r = place(4000, 3000, 1920, 1080, Fit::Cover);
        assert_eq!((r.width, r.height), (1920, 1440));
        assert_eq!(r.y, -180);
        assert_eq!(r.x, 0);
        let r = place(3000, 4000, 1920, 1080, Fit::Cover);
        assert_eq!((r.width, r.height, r.y), (1920, 2560, -740));
    }

    #[test]
    fn same_aspect_is_exact_and_small_sources_scale_up() {
        assert_eq!(
            place(1920, 1080, 960, 540, Fit::Contain),
            Rect {
                x: 0,
                y: 0,
                width: 960,
                height: 540
            }
        );
        assert_eq!(
            place(16, 9, 1920, 1080, Fit::Cover),
            Rect {
                x: 0,
                y: 0,
                width: 1920,
                height: 1080
            }
        );
        assert_eq!(place(0, 10, 100, 100, Fit::Contain).width, 0);
    }

    // ---- frame_placement (ADR-0022) ----

    fn ta(x: f64, y: f64, w: f64, h: f64) -> Area {
        Area {
            x,
            y,
            width: w,
            height: h,
        }
    }

    fn ca(x: u16, y: u16, w: u16, h: u16) -> CropArea {
        CropArea {
            x,
            y,
            width: w,
            height: h,
        }
    }

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-6
    }

    fn assert_area(a: Area, e: (f64, f64, f64, f64)) {
        assert!(
            close(a.x, e.0) && close(a.y, e.1) && close(a.width, e.2) && close(a.height, e.3),
            "{a:?} != {e:?}"
        );
    }

    const TARGET: Area = Area {
        x: 0.0,
        y: 0.0,
        width: 1920.0,
        height: 1080.0,
    };

    #[test]
    fn frame_identity_equals_place_exactly() {
        let srcs = [
            (4000, 3000),
            (3000, 4000),
            (1920, 1080),
            (1000, 1000),
            (100, 300),
            (7000, 1000),
        ];
        for fit in [Fit::Contain, Fit::Cover] {
            for s in srcs {
                let p =
                    frame_placement(s, TARGET, fit, None, &Transform::IDENTITY, NO_CAMERA).unwrap();
                let r = place(s.0, s.1, 1920, 1080, fit);
                assert_eq!(
                    (p.dst.x, p.dst.y, p.dst.width, p.dst.height),
                    (
                        r.x as f64,
                        r.y as f64,
                        f64::from(r.width),
                        f64::from(r.height)
                    )
                );
                assert_eq!(
                    (p.src.x, p.src.y, p.src.width, p.src.height),
                    (0.0, 0.0, 1.0, 1.0)
                );
                assert_eq!(p.rotation, 0.0);
            }
        }
    }

    #[test]
    fn frame_empty_input_is_none() {
        let id = Transform::IDENTITY;
        assert!(frame_placement((0, 10), TARGET, Fit::Contain, None, &id, NO_CAMERA).is_none());
        assert!(frame_placement((10, 0), TARGET, Fit::Cover, None, &id, NO_CAMERA).is_none());
        let empty = ta(0.0, 0.0, 0.0, 100.0);
        assert!(frame_placement((10, 10), empty, Fit::Cover, None, &id, NO_CAMERA).is_none());
    }

    #[test]
    fn frame_contain_with_area_is_centred_and_fits() {
        // 4000x3000 picture, area = right half: 2000x3000 px.
        let area = ca(5000, 0, 5000, 10_000);
        let p = frame_placement(
            (4000, 3000),
            TARGET,
            Fit::Contain,
            Some(area),
            &Transform::IDENTITY,
            NO_CAMERA,
        )
        .unwrap();
        assert_area(p.src, (0.5, 0.0, 0.5, 1.0));
        // aspect 2000/3000: height 1080, width 720, centred.
        assert_area(p.dst, ((1920.0 - 720.0) / 2.0, 0.0, 720.0, 1080.0));
    }

    #[test]
    fn frame_cover_with_frame_shaped_area_fills_the_target() {
        let area = CropArea::largest_of_aspect(4000.0, 3000.0, 16.0 / 9.0);
        let p = frame_placement(
            (4000, 3000),
            TARGET,
            Fit::Cover,
            Some(area),
            &Transform::IDENTITY,
            NO_CAMERA,
        )
        .unwrap();
        let (ax, ay, aw, ah) = area.in_pixels(4000.0, 3000.0);
        assert!(close(p.src.x, ax / 4000.0) && close(p.src.y, ay / 3000.0));
        assert!(close(p.src.width, aw / 4000.0) && close(p.src.height, ah / 3000.0));
        assert_area(p.dst, (0.0, 0.0, 1920.0, 1080.0));
    }

    #[test]
    fn frame_cover_with_narrow_area_contains_it_in_target_aspect() {
        let area = ca(4000, 3000, 1000, 4000);
        let p = frame_placement(
            (4000, 3000),
            TARGET,
            Fit::Cover,
            Some(area),
            &Transform::IDENTITY,
            NO_CAMERA,
        )
        .unwrap();
        let aspect = (p.src.width * 4000.0) / (p.src.height * 3000.0);
        assert!(close(aspect, 16.0 / 9.0), "aspect {aspect}");
        let (ax, ay, aw, ah) = area.in_pixels(4000.0, 3000.0);
        assert!(p.src.x * 4000.0 <= ax + 1e-6);
        assert!(p.src.y * 3000.0 <= ay + 1e-6);
        assert!((p.src.x + p.src.width) * 4000.0 >= ax + aw - 1e-6);
        assert!((p.src.y + p.src.height) * 3000.0 >= ay + ah - 1e-6);
        assert_area(p.dst, (0.0, 0.0, 1920.0, 1080.0));
    }

    #[test]
    fn frame_cover_window_past_the_picture_leaves_background() {
        // A square picture, whole as area, into 16:9: the window is wider than the picture.
        let p = frame_placement(
            (1000, 1000),
            TARGET,
            Fit::Cover,
            Some(CropArea::WHOLE),
            &Transform::IDENTITY,
            NO_CAMERA,
        )
        .unwrap();
        assert_area(p.src, (0.0, 0.0, 1.0, 1.0));
        assert_area(p.dst, ((1920.0 - 1080.0) / 2.0, 0.0, 1080.0, 1080.0));
    }

    #[test]
    fn frame_zoom_and_crop_compose_with_the_area() {
        let area = ca(2000, 2000, 4000, 4000);
        let t = Transform {
            zoom: 20_000,
            crop: clipforge_core::transform::Crop {
                left: 1000,
                top: 500,
                right: 2000,
                bottom: 0,
            },
            ..Transform::IDENTITY
        };
        let p = frame_placement(
            (1000, 1000),
            ta(0.0, 0.0, 800.0, 800.0),
            Fit::Contain,
            Some(area),
            &t,
            NO_CAMERA,
        )
        .unwrap();
        // The area is 0.2..0.6; the crop takes 0.1 / 0.2 / 0.05 of it.
        assert_area(
            p.src,
            (0.2 + 0.1 * 0.4, 0.2 + 0.05 * 0.4, 0.4 * 0.7, 0.4 * 0.95),
        );
    }

    #[test]
    fn frame_turned_clamp_keeps_the_kept_part_in_place() {
        let t = Transform {
            angle: 3000,
            x: 500,
            ..Transform::IDENTITY
        };
        let p = frame_placement(
            (1000, 1000),
            TARGET,
            Fit::Cover,
            Some(CropArea::WHOLE),
            &t,
            NO_CAMERA,
        )
        .unwrap();
        assert_area(p.src, (0.0, 0.0, 1.0, 1.0));
        // Unclamped: B = target and W = 1778 x 1000, centred on the picture.
        let u = t.place(TARGET, (1920.0, 1080.0));
        let ww = 1000.0 * 16.0 / 9.0;
        let (f0, f1) = ((ww - 1000.0) / 2.0 / ww, (ww + 1000.0) / 2.0 / ww);
        let kw = (f1 - f0) * u.dst.width;
        let kcx = u.dst.x + f0 * u.dst.width + kw / 2.0;
        let (cx, cy) = u.dst.centre();
        let (s, c) = u.rotation.sin_cos();
        let (dx, dy) = (kcx - cx, 0.0);
        let centre = (cx + dx * c - dy * s, cy + dx * s + dy * c);
        let expect = Placement {
            dst: ta(
                centre.0 - kw / 2.0,
                centre.1 - u.dst.height / 2.0,
                kw,
                u.dst.height,
            ),
            src: u.src,
            rotation: u.rotation,
        };
        for (a, b) in p.corners().iter().zip(expect.corners().iter()) {
            assert!(close(a.0, b.0) && close(a.1, b.1), "{a:?} vs {b:?}");
        }
    }

    #[test]
    fn frame_camera_never_leaves_the_area() {
        let area = ca(1000, 1000, 5000, 6000);
        for p in [0.0, 0.5, 1.0] {
            for m in [Motion::ZoomIn, Motion::PanLeft, Motion::ZoomOut] {
                let r = frame_placement(
                    (4000, 3000),
                    TARGET,
                    Fit::Contain,
                    Some(area),
                    &Transform::IDENTITY,
                    m.camera(p),
                )
                .unwrap();
                assert_area(r.src, (0.1, 0.1, 0.5, 0.6));
            }
        }
    }

    #[test]
    fn frame_cell_is_the_origin_placement_translated() {
        let area = Some(ca(1000, 500, 6000, 7000));
        for fit in [Fit::Contain, Fit::Cover] {
            let a = frame_placement(
                (4000, 3000),
                ta(0.0, 0.0, 400.0, 300.0),
                fit,
                area,
                &Transform::IDENTITY,
                NO_CAMERA,
            )
            .unwrap();
            let b = frame_placement(
                (4000, 3000),
                ta(100.0, 50.0, 400.0, 300.0),
                fit,
                area,
                &Transform::IDENTITY,
                NO_CAMERA,
            )
            .unwrap();
            assert_eq!(a.src, b.src);
            assert_area(
                b.dst,
                (a.dst.x + 100.0, a.dst.y + 50.0, a.dst.width, a.dst.height),
            );
        }
    }

    #[test]
    fn enlargement_of_whole_and_cropped_pictures() {
        let id = Transform::IDENTITY;
        let p = frame_placement((1000, 750), TARGET, Fit::Contain, None, &id, NO_CAMERA).unwrap();
        assert!(close(enlargement((1000, 750), &p), 1.44));
        // Cover of the whole picture: 1000 px wide into 1920 px.
        let whole = frame_placement((1000, 750), TARGET, Fit::Cover, None, &id, NO_CAMERA).unwrap();
        assert!(close(enlargement((1000, 750), &whole), 1.92));
        // A frame-shaped window of half the picture width: twice as much.
        let half = frame_placement(
            (1000, 750),
            TARGET,
            Fit::Cover,
            Some(ca(2500, 2500, 5000, 2813)),
            &id,
            NO_CAMERA,
        )
        .unwrap();
        let e = enlargement((1000, 750), &half);
        assert!((e - 3.84).abs() < 0.01, "{e}");
    }

    #[test]
    fn frame_identity_with_a_camera_is_bit_exact_with_picture_rect() {
        for fit in [Fit::Contain, Fit::Cover] {
            for camera in [(1.15, 0.03, -0.02), Motion::PanDown.camera(0.3)] {
                for s in [(4000, 3000), (3000, 4000), (1000, 1000)] {
                    let r = picture_rect(s, (1920, 1080), fit, None, camera).unwrap();
                    let p = frame_placement(s, TARGET, fit, None, &Transform::IDENTITY, camera)
                        .unwrap();
                    assert_eq!(
                        (p.dst.x, p.dst.y, p.dst.width, p.dst.height),
                        (r.x, r.y, r.width, r.height)
                    );
                }
            }
        }
    }

    #[test]
    fn frame_fill_with_an_edge_area_and_a_camera_always_covers_the_target() {
        let area = Some(ca(2000, 0, 6000, 2500));
        let motions = [
            Motion::ZoomIn,
            Motion::ZoomOut,
            Motion::PanLeft,
            Motion::PanRight,
            Motion::PanUp,
            Motion::PanDown,
        ];
        for m in motions {
            for i in 0..=10 {
                let camera = m.camera(f64::from(i) / 10.0);
                let p = frame_placement(
                    (3000, 4000),
                    TARGET,
                    Fit::Cover,
                    area,
                    &Transform::IDENTITY,
                    camera,
                )
                .unwrap();
                assert!(
                    p.dst.x <= 1e-6 && p.dst.x + p.dst.width >= 1920.0 - 1e-6,
                    "{m:?} {i}"
                );
                assert!(
                    p.dst.y <= 1e-6 && p.dst.y + p.dst.height >= 1080.0 - 1e-6,
                    "{m:?} {i}"
                );
                let w = area_window(3000.0, 4000.0, 1920.0 / 1080.0, area);
                assert!(close(p.src.x, w.x.max(0.0) / 3000.0));
            }
        }
    }

    #[test]
    fn visible_in_cuts_dst_to_the_target_and_src_by_the_same_share() {
        let p = frame_placement(
            (4000, 3000),
            TARGET,
            Fit::Cover,
            None,
            &Transform::IDENTITY,
            NO_CAMERA,
        )
        .unwrap();
        // 1920 x 1440 at y = -180 into the frame: the middle 3/4 of the height.
        let v = visible_in(p, TARGET);
        assert_area(v.dst, (0.0, 0.0, 1920.0, 1080.0));
        assert_area(v.src, (0.0, 0.125, 1.0, 0.75));
        // Inside already: unchanged.
        let c = frame_placement(
            (4000, 3000),
            TARGET,
            Fit::Contain,
            None,
            &Transform::IDENTITY,
            NO_CAMERA,
        )
        .unwrap();
        assert_eq!(visible_in(c, TARGET), c);
        // Wholly outside: empty.
        let out = visible_in(c, ta(5000.0, 0.0, 10.0, 10.0));
        assert_eq!((out.dst.width, out.src.width), (0.0, 0.0));
        // Turned: conservative, unchanged.
        let t = Transform {
            angle: 1000,
            zoom: 30_000,
            ..Transform::IDENTITY
        };
        let r = frame_placement((4000, 3000), TARGET, Fit::Contain, None, &t, NO_CAMERA).unwrap();
        assert_eq!(visible_in(r, TARGET), r);
    }

    #[test]
    fn frame_invalid_area_still_shows_the_picture() {
        let p = frame_placement(
            (4000, 3000),
            TARGET,
            Fit::Contain,
            Some(ca(0, 0, 0, 0)),
            &Transform::IDENTITY,
            NO_CAMERA,
        )
        .unwrap();
        assert!(p.dst.width > 0.0 && p.dst.height > 0.0);
    }

    mod prop {
        use super::*;
        use proptest::prelude::*;

        proptest! {
            #[test]
            fn frame_placement_invariants(
                sw in 1u32..8000, sh in 1u32..8000,
                tx in -500.0f64..500.0, ty in -500.0f64..500.0,
                tw in 20u32..3000, th in 20u32..3000,
                ax in 0u16..10_000, ay in 0u16..10_000,
                aw in 0u16..=10_000, ah in 0u16..=10_000,
            ) {
                let id = Transform::IDENTITY;
                let t0 = ta(0.0, 0.0, f64::from(tw), f64::from(th));
                // identity, no area, no camera == place()
                for fit in [Fit::Contain, Fit::Cover] {
                    let p = frame_placement((sw, sh), t0, fit, None, &id, NO_CAMERA).unwrap();
                    let r = place(sw, sh, tw, th, fit);
                    prop_assert_eq!(
                        (p.dst.x, p.dst.y, p.dst.width, p.dst.height),
                        (r.x as f64, r.y as f64, f64::from(r.width), f64::from(r.height))
                    );
                }
                let area = ca(ax, ay, aw, ah).clamped();
                for fit in [Fit::Contain, Fit::Cover] {
                    let a = frame_placement((sw, sh), t0, fit, Some(area), &id, NO_CAMERA).unwrap();
                    let b = frame_placement(
                        (sw, sh),
                        ta(tx, ty, f64::from(tw), f64::from(th)),
                        fit,
                        Some(area),
                        &id,
                        NO_CAMERA,
                    ).unwrap();
                    prop_assert!(a.dst.width >= 0.0 && a.dst.height >= 0.0);
                    let e = enlargement((sw, sh), &a);
                    prop_assert!(e.is_finite() && e >= 0.0);
                    prop_assert!((b.dst.x - a.dst.x - tx).abs() < 1e-6);
                    prop_assert!((b.dst.y - a.dst.y - ty).abs() < 1e-6);
                    prop_assert!((b.dst.width - a.dst.width).abs() < 1e-6);
                    if fit == Fit::Cover {
                        // src contains the area when the window fits the picture on both axes.
                        let (px, py, pw, ph) = area.in_pixels(f64::from(sw), f64::from(sh));
                        let (fw, fh) = (a.src.width * f64::from(sw), a.src.height * f64::from(sh));
                        if fw < f64::from(sw) - 1e-6 && fh < f64::from(sh) - 1e-6 {
                            let e = 1e-6;
                            prop_assert!(a.src.x * f64::from(sw) <= px + e);
                            prop_assert!(a.src.y * f64::from(sh) <= py + e);
                            prop_assert!((a.src.x + a.src.width) * f64::from(sw) >= px + pw - e);
                            prop_assert!((a.src.y + a.src.height) * f64::from(sh) >= py + ph - e);
                        }
                    }
                }
            }

            #[test]
            fn frame_placement_stays_inside_the_picture(
                sw in 1u32..8000, sh in 1u32..8000,
                tx in 0.0f64..500.0, ty in 0.0f64..500.0,
                tw in 20.0f64..3000.0, th in 20.0f64..3000.0,
                cover in any::<bool>(),
                ax in 0u16..10_000, ay in 0u16..10_000,
                aw in 0u16..=10_000, ah in 0u16..=10_000, has_area in any::<bool>(),
                zoom in 1_000u32..100_000, x in -20_000i32..20_000, y in -20_000i32..20_000,
                angle in -18_000i32..18_000,
                cl in 0u16..4000, ct in 0u16..4000, cr in 0u16..4000, cb in 0u16..4000,
                cz in 1.0f64..1.5, cx in -0.3f64..0.3, cy in -0.3f64..0.3,
            ) {
                let area = has_area.then(|| ca(ax, ay, aw, ah).clamped());
                let t = Transform {
                    zoom, x, y, angle,
                    crop: clipforge_core::transform::Crop {
                        left: cl, top: ct, right: cr, bottom: cb,
                    },
                }.clamped();
                let fit = if cover { Fit::Cover } else { Fit::Contain };
                let p = frame_placement((sw, sh), ta(tx, ty, tw, th), fit, area, &t, (cz, cx, cy))
                    .unwrap();
                let e = 1e-9;
                prop_assert!(p.src.x >= -e && p.src.y >= -e);
                prop_assert!(p.src.x + p.src.width <= 1.0 + e);
                prop_assert!(p.src.y + p.src.height <= 1.0 + e);
                prop_assert!(p.src.width >= 0.0 && p.src.height >= 0.0);
                for v in [p.dst.x, p.dst.y, p.dst.width, p.dst.height, p.rotation,
                          p.src.x, p.src.y, p.src.width, p.src.height] {
                    prop_assert!(v.is_finite());
                }
            }
        }
    }
}
