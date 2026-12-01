//! Which part of a stored thumbnail a cell shows, and how it is placed and
//! turned, so the timeline and collage cells match the monitor
//! (`render::layout::picture_rect` / `cell_rect` use the same
//! `core::focus::crop_window`). Pure; only `clipforge_core` and `std`, so the
//! screenshot binary can include this file with `#[path]`.

use clipforge_core::focus::crop_window;
use clipforge_core::transform::Area;
use clipforge_core::{Clip, Fit, Focus, Project, Quarter, Transform};

/// Picture area of a timeline card: `clip-height` 100 px − 3 px type stripe
/// − 24 px footer (`Theme.control-height-s`), see `ClipView` in editor.slint.
pub(crate) const CARD_PICTURE_HEIGHT: f32 = 73.0;
/// The type-colour stripe above the picture area.
pub(crate) const CARD_STRIPE_HEIGHT: f32 = 3.0;

/// Which part of a stored thumbnail a cell shows and how (mirrors the Slint
/// `ThumbCrop`). `Default` (all zero) = "no crop computed".
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct ThumbCrop {
    /// The image element's box before turning: x and width as fractions of
    /// the cell width, y and height as fractions of the cell height.
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    /// The section of the stored thumbnail shown, in its pixels (clamped to it).
    pub clip_x: i32,
    pub clip_y: i32,
    pub clip_width: i32,
    pub clip_height: i32,
    /// Clockwise turn of the element about its centre: 0, 90, 180 or 270.
    pub angle: f32,
}

/// The crop for a stored thumbnail of size `thumb` (already turned by the
/// library fix, `MediaRef.rotate`) drawn turned clockwise by `extra` into a
/// cell whose on-screen aspect is `cell_aspect` (w / h).
///
/// 1. Turned size `(rw, rh)` is `thumb`, swapped for quarter turns of 90/270.
/// 2. `Fit::Cover`: the window is `crop_window(rw, rh, cell_aspect, focus)`
///    (`focus` is in the turned picture's space; `None` = centre crop).
///    `Fit::Contain`: the whole picture, letterboxed in the cell.
/// 3. The visible part is the window clipped to the picture; where the window
///    reaches past the picture only that part is drawn.
/// 4. The visible part is mapped back to stored pixels (rounded outward,
///    clamped) and the element box is un-turned for 90/270.
#[must_use]
pub(crate) fn thumb_crop(
    thumb: (u32, u32),
    extra: Quarter,
    focus: Option<Focus>,
    fit: Fit,
    cell_aspect: f64,
) -> ThumbCrop {
    let (tw, th) = (f64::from(thumb.0), f64::from(thumb.1));
    if !(tw > 0.0 && th > 0.0 && cell_aspect > 0.0 && cell_aspect.is_finite()) {
        return ThumbCrop::default();
    }
    let (rw, rh) = if extra.swaps_dimensions() {
        (th, tw)
    } else {
        (tw, th)
    };
    // Visible part in turned pixels and its box in the cell (fractions).
    let (ix0, iy0, ix1, iy1, dx, dy, dw, dh);
    match fit {
        Fit::Cover => {
            let win = crop_window(rw, rh, cell_aspect, focus);
            if !(win.width > 0.0 && win.height > 0.0) {
                return ThumbCrop::default();
            }
            ix0 = win.x.max(0.0);
            iy0 = win.y.max(0.0);
            ix1 = (win.x + win.width).min(rw);
            iy1 = (win.y + win.height).min(rh);
            if ix1 <= ix0 || iy1 <= iy0 {
                return ThumbCrop::default();
            }
            dx = (ix0 - win.x) / win.width;
            dy = (iy0 - win.y) / win.height;
            dw = (ix1 - ix0) / win.width;
            dh = (iy1 - iy0) / win.height;
        }
        Fit::Contain => {
            (ix0, iy0, ix1, iy1) = (0.0, 0.0, rw, rh);
            let pa = rw / rh;
            if pa > cell_aspect {
                dw = 1.0;
                dh = cell_aspect / pa;
                dx = 0.0;
                dy = (1.0 - dh) / 2.0;
            } else {
                dh = 1.0;
                dw = pa / cell_aspect;
                dy = 0.0;
                dx = (1.0 - dw) / 2.0;
            }
        }
    }
    finish(
        thumb,
        extra,
        (ix0, iy0, ix1, iy1),
        (dx, dy, dw, dh),
        cell_aspect,
        0.0,
    )
}

/// Maps a visible part of the turned picture (`vis`, turned pixels) drawn in
/// the box `boxf` (fractions of the cell) back to stored pixels and the
/// un-turned element box; `extra_angle` degrees come on top of the quarter.
fn finish(
    thumb: (u32, u32),
    extra: Quarter,
    vis: (f64, f64, f64, f64),
    boxf: (f64, f64, f64, f64),
    cell_aspect: f64,
    extra_angle: f64,
) -> ThumbCrop {
    let (tw, th) = (f64::from(thumb.0), f64::from(thumb.1));
    let (ix0, iy0, ix1, iy1) = vis;
    let (dx, dy, dw, dh) = boxf;
    // Back to stored pixels (clockwise turns).
    let (sx0, sx1, sy0, sy1, angle) = match extra {
        Quarter::None => (ix0, ix1, iy0, iy1, 0.0),
        Quarter::Cw90 => (iy0, iy1, th - ix1, th - ix0, 90.0),
        Quarter::Cw180 => (tw - ix1, tw - ix0, th - iy1, th - iy0, 180.0),
        Quarter::Cw270 => (tw - iy1, tw - iy0, ix0, ix1, 270.0),
    };
    let clamp = |v: f64, max: f64| v.clamp(0.0, max);
    let cx0 = clamp(sx0.floor(), tw);
    let cy0 = clamp(sy0.floor(), th);
    let cx1 = clamp(sx1.ceil(), tw);
    let cy1 = clamp(sy1.ceil(), th);
    // Element box before turning.
    let (ex, ey, ew, eh) = if extra.swaps_dimensions() {
        let w = dh / cell_aspect;
        let h = dw * cell_aspect;
        (dx + dw / 2.0 - w / 2.0, dy + dh / 2.0 - h / 2.0, w, h)
    } else {
        (dx, dy, dw, dh)
    };
    #[allow(clippy::cast_possible_truncation)]
    ThumbCrop {
        x: ex as f32,
        y: ey as f32,
        width: ew as f32,
        height: eh as f32,
        clip_x: cx0 as i32,
        clip_y: cy0 as i32,
        clip_width: (cx1 - cx0) as i32,
        clip_height: (cy1 - cy0) as i32,
        angle: angle + extra_angle as f32,
    }
}

/// `thumb_crop` plus the clip's free transform (ADR-0021).
#[must_use]
pub(crate) fn thumb_crop_transformed(
    thumb: (u32, u32),
    extra: Quarter,
    focus: Option<Focus>,
    fit: Fit,
    cell_aspect: f64,
    transform: &Transform,
) -> ThumbCrop {
    if transform.is_identity() {
        return thumb_crop(thumb, extra, focus, fit, cell_aspect);
    }
    let (tw, th) = (f64::from(thumb.0), f64::from(thumb.1));
    if !(tw > 0.0 && th > 0.0 && cell_aspect > 0.0 && cell_aspect.is_finite()) {
        return ThumbCrop::default();
    }
    let (rw, rh) = if extra.swaps_dimensions() {
        (th, tw)
    } else {
        (tw, th)
    };
    // The card as a frame of height 1; where the fit puts the whole picture.
    let frame = (cell_aspect, 1.0);
    let base = match fit {
        Fit::Cover => {
            let win = crop_window(rw, rh, cell_aspect, focus);
            if !(win.width > 0.0 && win.height > 0.0) {
                return ThumbCrop::default();
            }
            let k = 1.0 / win.height;
            Area {
                x: -win.x * k,
                y: -win.y * k,
                width: rw * k,
                height: rh * k,
            }
        }
        Fit::Contain => {
            let pa = rw / rh;
            let (w, h) = if pa > cell_aspect {
                (cell_aspect, cell_aspect / pa)
            } else {
                (pa, 1.0)
            };
            Area {
                x: (cell_aspect - w) / 2.0,
                y: (1.0 - h) / 2.0,
                width: w,
                height: h,
            }
        }
    };
    let p = transform.place(base, frame);
    let (dx, dy) = (p.dst.x / cell_aspect, p.dst.y);
    let (dw, dh) = (p.dst.width / cell_aspect, p.dst.height);
    if !(dw > 0.0 && dh > 0.0 && dw.is_finite() && dh.is_finite()) {
        return ThumbCrop::default();
    }
    let vis = (
        p.src.x * rw,
        p.src.y * rh,
        (p.src.x + p.src.width) * rw,
        (p.src.y + p.src.height) * rh,
    );
    finish(
        thumb,
        extra,
        vis,
        (dx, dy, dw, dh),
        cell_aspect,
        f64::from(transform.angle) / 100.0,
    )
}

/// On-screen aspect of a collage cell (fractions `w`, `h` of the frame) when
/// the collage is drawn at the project's frame aspect (monitor, inspector).
#[must_use]
pub(crate) fn frame_cell_aspect(w: f64, h: f64, frame_aspect: f64) -> f64 {
    w * frame_aspect / h
}

/// On-screen aspect of a collage cell on a timeline card of `card_width` px:
/// the whole frame is squeezed into the card's picture area.
#[must_use]
pub(crate) fn card_cell_aspect(w: f64, h: f64, card_width: f32) -> f64 {
    w * f64::from(card_width) / (h * f64::from(CARD_PICTURE_HEIGHT))
}

/// The crop of a single photo or video clip's card. The stored thumbnail is
/// already turned by the library fix, so only the clip's own turn is added;
/// the focus turns with the full rotation (`Project::clip_rotation`).
#[must_use]
pub(crate) fn clip_card_crop(
    project: &Project,
    clip: &Clip,
    thumb: (u32, u32),
    card_width: f32,
) -> ThumbCrop {
    thumb_crop_transformed(
        thumb,
        clip.rotate,
        project.focus_for(clip.media, project.clip_rotation(clip)),
        clip.fit,
        f64::from(card_width) / f64::from(CARD_PICTURE_HEIGHT),
        if clip.is_photo() {
            &clip.transform
        } else {
            &Transform::IDENTITY
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use clipforge_core::Crop;

    fn focus(x: u16, y: u16, rx: u16, ry: u16) -> Focus {
        Focus { x, y, rx, ry }
    }

    fn near(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-4
    }

    fn box_is(c: &ThumbCrop, x: f32, y: f32, w: f32, h: f32) -> bool {
        near(c.x, x) && near(c.y, y) && near(c.width, w) && near(c.height, h)
    }

    #[test]
    fn without_a_focus_cover_crops_the_centre() {
        let c = thumb_crop((256, 128), Quarter::None, None, Fit::Cover, 1.0);
        assert_eq!((c.clip_x, c.clip_width), (64, 128));
        assert_eq!((c.clip_y, c.clip_height), (0, 128));
        assert!(box_is(&c, 0.0, 0.0, 1.0, 1.0));
        assert!(near(c.angle, 0.0));
    }

    #[test]
    fn an_off_centre_focus_moves_the_crop_in_a_tall_collage_cell() {
        let f = focus(1_000, 5_000, 500, 500);
        let c = thumb_crop((256, 144), Quarter::None, Some(f), Fit::Cover, 0.5);
        let w = crop_window(256.0, 144.0, 0.5, Some(f));
        assert_eq!(c.clip_x, 0);
        assert!((c.clip_width - 72).abs() <= 1, "{}", c.clip_width);
        assert_eq!(c.clip_x, w.x.floor() as i32);
        assert_eq!(c.clip_width, (w.x + w.width).ceil() as i32);
    }

    #[test]
    fn a_fill_frame_card_crops_around_the_focus() {
        let f = focus(5_000, 800, 500, 500);
        let c = thumb_crop((120, 160), Quarter::None, Some(f), Fit::Cover, 160.0 / 73.0);
        assert_eq!(c.clip_y, 0);
        assert!(c.clip_height < 160);
        assert_eq!((c.clip_x, c.clip_width), (0, 120));
    }

    #[test]
    fn fit_inside_letterboxes_the_whole_picture() {
        let c = thumb_crop((256, 128), Quarter::None, None, Fit::Contain, 1.0);
        assert_eq!(
            (c.clip_x, c.clip_y, c.clip_width, c.clip_height),
            (0, 0, 256, 128)
        );
        assert!(box_is(&c, 0.0, 0.25, 1.0, 0.5));
        let c = thumb_crop((256, 128), Quarter::None, None, Fit::Contain, 4.0);
        assert!(box_is(&c, 0.25, 0.0, 0.5, 1.0));
    }

    #[test]
    fn a_quarter_turn_swaps_the_box_and_maps_the_section_back() {
        let c = thumb_crop((256, 128), Quarter::Cw90, None, Fit::Contain, 1.0);
        assert!(box_is(&c, 0.0, 0.25, 1.0, 0.5));
        assert_eq!(
            (c.clip_x, c.clip_y, c.clip_width, c.clip_height),
            (0, 0, 256, 128)
        );
        assert!(near(c.angle, 90.0));

        // Cover: turned 128x256, square cell, focus near the top of the turned picture.
        let f = focus(5_000, 1_000, 500, 500);
        let c = thumb_crop((256, 128), Quarter::Cw90, Some(f), Fit::Cover, 1.0);
        let w = crop_window(128.0, 256.0, 1.0, Some(f));
        let (ix0, iy0, ix1, iy1) = (w.x, w.y, w.x + w.width, w.y + w.height);
        assert_eq!(c.clip_x, iy0.floor() as i32);
        assert_eq!(c.clip_width, iy1.ceil() as i32 - iy0.floor() as i32);
        assert_eq!(c.clip_y, (128.0 - ix1).floor() as i32);
        assert_eq!(
            c.clip_height,
            (128.0 - ix0).ceil() as i32 - (128.0 - ix1).floor() as i32
        );
        assert!(box_is(&c, 0.0, 0.0, 1.0, 1.0));
        assert!(near(c.angle, 90.0));
    }

    #[test]
    fn a_half_turn_and_three_quarters_map_back_too() {
        let c = thumb_crop((256, 128), Quarter::Cw180, None, Fit::Cover, 1.0);
        assert_eq!((c.clip_x, c.clip_width), (64, 128));
        assert!(near(c.angle, 180.0));
        let c = thumb_crop((256, 128), Quarter::Cw270, None, Fit::Cover, 1.0);
        // Turned 128x256 cut to 128x128 in the middle: stored x 64..192.
        assert_eq!(
            (c.clip_x, c.clip_width, c.clip_y, c.clip_height),
            (64, 128, 0, 128)
        );
        assert!(near(c.angle, 270.0));
    }

    #[test]
    fn a_focus_window_past_the_picture_shows_only_the_picture_part() {
        // Huge ellipse in a tall cell: the window is wider than the picture.
        let f = focus(5_000, 5_000, 10_000, 10_000);
        let c = thumb_crop((256, 128), Quarter::None, Some(f), Fit::Cover, 0.5);
        assert!(c.width < 1.0 || c.height < 1.0);
        assert!(c.clip_x >= 0 && c.clip_x + c.clip_width <= 256);
        assert!(c.clip_y >= 0 && c.clip_y + c.clip_height <= 128);
        assert!(c.x >= 0.0 && c.x + c.width <= 1.0 + 1e-4);
        assert!(c.y >= 0.0 && c.y + c.height <= 1.0 + 1e-4);
    }

    #[test]
    fn degenerate_input_gives_the_default() {
        assert_eq!(
            thumb_crop((0, 10), Quarter::None, None, Fit::Cover, 1.0),
            ThumbCrop::default()
        );
        assert_eq!(
            thumb_crop((10, 10), Quarter::None, None, Fit::Contain, 0.0),
            ThumbCrop::default()
        );
    }

    #[test]
    fn crops_are_cheap() {
        let f = focus(3_000, 4_000, 1_500, 1_500);
        let mut last = ThumbCrop::default();
        for i in 0..10_000 {
            let q = [Quarter::None, Quarter::Cw90, Quarter::Cw180, Quarter::Cw270][i % 4];
            last = thumb_crop((256, 144), q, Some(f), Fit::Cover, 1.5);
        }
        assert!(last.clip_width > 0 && last.clip_height > 0);
    }

    #[test]
    fn card_cells_use_the_card_shape_not_the_frame_shape() {
        let card = card_cell_aspect(0.5, 1.0, 160.0);
        assert!((card - 80.0 / 73.0).abs() < 1e-9, "{card}");
        let frame = frame_cell_aspect(0.5, 1.0, 16.0 / 9.0);
        assert!((card - frame).abs() > 0.1);
    }

    #[test]
    fn a_turned_clip_uses_the_full_rotation_for_the_focus_and_the_extra_turn_for_the_image() {
        use clipforge_core::project::{MediaRef, RefKind};
        use clipforge_core::{MediaId, Ticks};
        let id = MediaId::new();
        let f = focus(2_000, 3_000, 500, 500);
        let mut p = Project::new();
        p.media.insert(
            id,
            MediaRef {
                rotate: Quarter::Cw90,
                focus: Some(f),
                ..MediaRef::new(id, RefKind::Photo, "/a.jpg")
            },
        );
        let mut clip = Clip::photo(id, Ticks::from_seconds(3));
        clip.rotate = Quarter::Cw90;
        clip.fit = Fit::Cover;
        let got = clip_card_crop(&p, &clip, (120, 160), 160.0);
        // Image: only the clip's own turn on top of the library fix.
        assert!(near(got.angle, 90.0));
        // Focus: library fix plus the clip's turn, i.e. 180 degrees.
        let want = thumb_crop(
            (120, 160),
            Quarter::Cw90,
            Some(f.rotated(Quarter::Cw180)),
            Fit::Cover,
            160.0 / 73.0,
        );
        assert_eq!(got, want);
        let only_extra = thumb_crop(
            (120, 160),
            Quarter::Cw90,
            Some(f.rotated(Quarter::Cw90)),
            Fit::Cover,
            160.0 / 73.0,
        );
        assert_ne!(got, only_extra);
    }

    fn tr(f: impl FnOnce(&mut Transform)) -> Transform {
        let mut t = Transform::IDENTITY;
        f(&mut t);
        t
    }

    #[test]
    fn identity_transform_gives_the_plain_crop() {
        let f = focus(3_000, 6_000, 700, 700);
        for fit in [Fit::Contain, Fit::Cover] {
            for aspect in [0.5, 1.0, 160.0 / 73.0, 4.0] {
                for focus in [None, Some(f)] {
                    for q in [Quarter::None, Quarter::Cw90, Quarter::Cw180, Quarter::Cw270] {
                        let want = thumb_crop((256, 144), q, focus, fit, aspect);
                        let got = thumb_crop_transformed(
                            (256, 144),
                            q,
                            focus,
                            fit,
                            aspect,
                            &Transform::IDENTITY,
                        );
                        assert_eq!(got, want);
                    }
                }
            }
        }
    }

    #[test]
    fn zoomed_card_shows_the_centre() {
        let t = tr(|t| t.zoom = 20_000);
        let c = thumb_crop_transformed((256, 128), Quarter::None, None, Fit::Cover, 1.0, &t);
        // Whole picture is 4x2 cells wide / 2 cells high... box 2x the Cover box.
        assert!(near(c.height, 2.0) && near(c.width, 4.0), "{c:?}");
        // Centred on the cell.
        assert!(near(c.x + c.width / 2.0, 0.5) && near(c.y + c.height / 2.0, 0.5));
        // The whole thumbnail is the section; the cell centre is its centre.
        assert_eq!(
            (c.clip_x, c.clip_y, c.clip_width, c.clip_height),
            (0, 0, 256, 128)
        );
    }

    #[test]
    fn offset_card_moves_the_box() {
        let plain = thumb_crop_transformed(
            (256, 128),
            Quarter::None,
            None,
            Fit::Contain,
            2.0,
            &Transform::IDENTITY,
        );
        let t = tr(|t| t.x = 2_500);
        let c = thumb_crop_transformed((256, 128), Quarter::None, None, Fit::Contain, 2.0, &t);
        assert!(near(c.x - plain.x, 0.25), "{c:?} {plain:?}");
        assert!(near(c.y, plain.y) && near(c.width, plain.width));
    }

    #[test]
    fn cropped_card_shows_less_of_the_thumbnail() {
        let t = tr(|t| {
            t.crop = Crop {
                left: 5_000,
                ..Crop::default()
            }
        });
        // Cover picture that exactly fits the cell.
        let c = thumb_crop_transformed((128, 128), Quarter::None, None, Fit::Cover, 1.0, &t);
        assert_eq!((c.clip_x, c.clip_width), (64, 64));
        assert_eq!((c.clip_y, c.clip_height), (0, 128));
        assert!(box_is(&c, 0.5, 0.0, 0.5, 1.0), "{c:?}");
    }

    #[test]
    fn free_angle_adds_to_the_quarter_turn() {
        let t = tr(|t| t.angle = 1_500);
        let c = thumb_crop_transformed((256, 128), Quarter::Cw90, None, Fit::Cover, 1.0, &t);
        assert!(near(c.angle, 105.0), "{}", c.angle);
        let c = thumb_crop_transformed((256, 128), Quarter::None, None, Fit::Cover, 1.0, &t);
        assert!(near(c.angle, 15.0));
    }

    #[test]
    fn clip_card_crop_uses_the_clip_transform() {
        use clipforge_core::project::{MediaRef, RefKind};
        use clipforge_core::{MediaId, Ticks};
        let id = MediaId::new();
        let mut p = Project::new();
        p.media
            .insert(id, MediaRef::new(id, RefKind::Photo, "/a.jpg"));
        let mut clip = Clip::photo(id, Ticks::from_seconds(3));
        clip.fit = Fit::Cover;
        let plain = clip_card_crop(&p, &clip, (120, 160), 160.0);
        clip.transform.zoom = 20_000;
        clip.transform.angle = 1_000;
        let got = clip_card_crop(&p, &clip, (120, 160), 160.0);
        assert_ne!(got, plain);
        assert!(near(got.angle, 10.0));
        // Videos keep the plain crop.
        let mut v = clip.clone();
        v.source = clipforge_core::project::ClipSource::Video {
            in_point: Ticks::ZERO,
            out_point: Ticks::from_seconds(3),
        };
        assert_eq!(clip_card_crop(&p, &v, (120, 160), 160.0), plain);
    }
}
