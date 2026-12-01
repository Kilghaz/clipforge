//! Placing a picture into a frame or a collage cell.

use clipforge_core::Fit;
use clipforge_core::Transform;
use clipforge_core::collage::CellRect;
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

#[cfg(test)]
mod tests {
    use super::*;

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
}
