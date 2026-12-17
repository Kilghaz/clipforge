//! Which part of a stored thumbnail a cell shows, and how it is placed and
//! turned, so the timeline and collage cells match the monitor
//! (both use `render::layout::frame_placement`). Pure; only `clipforge_core` and `std`, so the
//! screenshot binary can include this file with `#[path]`.

use clipforge_core::transform::Area;
use clipforge_core::{Clip, CropArea, Fit, Project, Quarter, Transform};
use clipforge_render::{NO_CAMERA, frame_placement, visible_in};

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
/// The part of the picture that shows and where it lands come from
/// `frame_placement`, the renderer's own geometry (ADR-0022), with the cell as
/// the target. `area` is the crop area in the turned picture's space
/// (`Project::crop_for`); `None` = whole picture. The visible part is mapped
/// back to stored pixels (rounded outward, clamped) and the element box is
/// un-turned for 90/270.
#[must_use]
#[allow(dead_code)] // the screenshot binary and the tests use it; the app uses `thumb_crop_transformed`
pub(crate) fn thumb_crop(
    thumb: (u32, u32),
    extra: Quarter,
    area: Option<CropArea>,
    fit: Fit,
    cell_aspect: f64,
) -> ThumbCrop {
    thumb_crop_transformed(thumb, extra, area, fit, cell_aspect, &Transform::IDENTITY)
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
    // Float noise must not widen a section that lies on whole pixels.
    const EPS: f64 = 1e-6;
    let cx0 = clamp((sx0 + EPS).floor(), tw);
    let cy0 = clamp((sy0 + EPS).floor(), th);
    let cx1 = clamp((sx1 - EPS).ceil(), tw);
    let cy1 = clamp((sy1 - EPS).ceil(), th);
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
    area: Option<CropArea>,
    fit: Fit,
    cell_aspect: f64,
    transform: &Transform,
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
    // The card as a frame of height `SCALE` px (a size the renderer's whole
    // pixel maths is exact enough for); results are divided by `SCALE` again.
    const SCALE: f64 = 1000.0;
    let target = Area {
        x: 0.0,
        y: 0.0,
        width: cell_aspect * SCALE,
        height: SCALE,
    };
    let Some(p) = frame_placement(
        (thumb_side(rw), thumb_side(rh)),
        target,
        fit,
        area,
        transform,
        NO_CAMERA,
    ) else {
        return ThumbCrop::default();
    };
    // Only what lies inside the card is drawn.
    let p = visible_in(p, target);
    let (dx, dy) = (p.dst.x / target.width, p.dst.y / SCALE);
    let (dw, dh) = (p.dst.width / target.width, p.dst.height / SCALE);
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

/// A thumbnail side as whole pixels for `frame_placement` (never zero).
fn thumb_side(v: f64) -> u32 {
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let n = v.round() as u32;
    n.max(1)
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
/// the crop area turns with the full rotation (`Project::clip_rotation`).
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
        project.crop_for(clip.media, project.clip_rotation(clip)),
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
    use clipforge_core::crop::crop_window;

    fn area(x: u16, y: u16, width: u16, height: u16) -> CropArea {
        CropArea {
            x,
            y,
            width,
            height,
        }
    }

    fn near(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-4
    }

    fn box_is(c: &ThumbCrop, x: f32, y: f32, w: f32, h: f32) -> bool {
        near(c.x, x) && near(c.y, y) && near(c.width, w) && near(c.height, h)
    }

    #[test]
    fn without_an_area_cover_crops_the_centre() {
        let c = thumb_crop((256, 128), Quarter::None, None, Fit::Cover, 1.0);
        assert_eq!((c.clip_x, c.clip_width), (64, 128));
        assert_eq!((c.clip_y, c.clip_height), (0, 128));
        assert!(box_is(&c, 0.0, 0.0, 1.0, 1.0));
        assert!(near(c.angle, 0.0));
    }

    #[test]
    fn an_off_centre_area_moves_the_crop_in_a_tall_collage_cell() {
        let f = area(0, 3_000, 2_000, 4_000);
        let c = thumb_crop((256, 144), Quarter::None, Some(f), Fit::Cover, 0.5);
        let w = crop_window(256.0, 144.0, 0.5, Some(f));
        assert_eq!(c.clip_x, 0);
        assert!((c.clip_width - 52).abs() <= 1, "{}", c.clip_width);
        assert_eq!(c.clip_x, w.x.floor() as i32);
        assert_eq!(c.clip_width, (w.x + w.width).ceil() as i32);
    }

    #[test]
    fn a_fill_frame_card_crops_around_the_area() {
        let f = area(3_000, 0, 4_000, 1_600);
        let c = thumb_crop((120, 160), Quarter::None, Some(f), Fit::Cover, 160.0 / 73.0);
        assert_eq!(c.clip_y, 0);
        assert!(c.clip_height < 160);
        // The window is the smallest card-shaped one around the area (x 36..84).
        assert!(c.clip_x <= 36 && c.clip_x + c.clip_width >= 84, "{c:?}");
        assert!(c.clip_width < 120);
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

        // Cover: turned 128x256, square cell, crop area near the top of the turned picture.
        let f = area(3_500, 0, 3_000, 2_000);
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
    fn an_area_window_past_the_picture_shows_only_the_picture_part() {
        // Huge ellipse in a tall cell: the window is wider than the picture.
        let f = area(0, 0, 10_000, 10_000);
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
        let f = area(2_000, 3_000, 3_000, 3_000);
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
    fn a_turned_clip_uses_the_full_rotation_for_the_area_and_the_extra_turn_for_the_image() {
        use clipforge_core::project::{MediaRef, RefKind};
        use clipforge_core::{MediaId, Ticks};
        let id = MediaId::new();
        let f = area(1_000, 2_000, 2_000, 2_000);
        let mut p = Project::new();
        p.media.insert(
            id,
            MediaRef {
                rotate: Quarter::Cw90,
                crop: Some(f),
                ..MediaRef::new(id, RefKind::Photo, "/a.jpg")
            },
        );
        let mut clip = Clip::photo(id, Ticks::from_seconds(3));
        clip.rotate = Quarter::Cw90;
        clip.fit = Fit::Cover;
        let got = clip_card_crop(&p, &clip, (120, 160), 160.0);
        // Image: only the clip's own turn on top of the library fix.
        assert!(near(got.angle, 90.0));
        // Crop area: library fix plus the clip's turn, i.e. 180 degrees.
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
        let f = area(2_000, 5_000, 3_000, 3_000);
        for fit in [Fit::Contain, Fit::Cover] {
            for aspect in [0.5, 1.0, 160.0 / 73.0, 4.0] {
                for area in [None, Some(f)] {
                    for q in [Quarter::None, Quarter::Cw90, Quarter::Cw180, Quarter::Cw270] {
                        let want = thumb_crop((256, 144), q, area, fit, aspect);
                        let got = thumb_crop_transformed(
                            (256, 144),
                            q,
                            area,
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
        // Zoomed 2x the picture would be 4x2 cells; only the centre cell shows.
        assert!(box_is(&c, 0.0, 0.0, 1.0, 1.0), "{c:?}");
        assert_eq!(
            (c.clip_x, c.clip_y, c.clip_width, c.clip_height),
            (96, 32, 64, 64)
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
        // Moved right by a quarter of the card; the part past the edge is cut.
        assert!(near(c.x - plain.x, 0.25), "{c:?} {plain:?}");
        assert!(near(c.y, plain.y) && near(c.width, plain.width - 0.25));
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

    /// The card shows what `frame_placement` says for the card as the target.
    fn expected(
        thumb: (u32, u32),
        fit: Fit,
        a: Option<CropArea>,
        aspect: f64,
        t: &Transform,
    ) -> (f64, f64, f64, f64) {
        let target = Area {
            x: 0.0,
            y: 0.0,
            width: aspect * 1000.0,
            height: 1000.0,
        };
        let Some(p) = frame_placement(thumb, target, fit, a, t, NO_CAMERA) else {
            return (f64::NAN, f64::NAN, f64::NAN, f64::NAN); // fails the comparison
        };
        let p = visible_in(p, target);
        (p.src.x, p.src.y, p.src.width, p.src.height)
    }

    fn shown(c: &ThumbCrop, thumb: (u32, u32)) -> (f64, f64, f64, f64) {
        let (w, h) = (f64::from(thumb.0), f64::from(thumb.1));
        (
            f64::from(c.clip_x) / w,
            f64::from(c.clip_y) / h,
            f64::from(c.clip_width) / w,
            f64::from(c.clip_height) / h,
        )
    }

    fn within_a_pixel(got: (f64, f64, f64, f64), want: (f64, f64, f64, f64), thumb: (u32, u32)) {
        let px = 1.5 / f64::from(thumb.0.min(thumb.1));
        assert!(
            (got.0 - want.0).abs() <= px
                && (got.1 - want.1).abs() <= px
                && (got.2 - want.2).abs() <= 2.0 * px
                && (got.3 - want.3).abs() <= 2.0 * px,
            "{got:?} vs {want:?}"
        );
    }

    #[test]
    fn a_card_crop_equals_frame_placement() {
        let thumb = (256, 144);
        let a = area(1_000, 2_000, 4_000, 5_000);
        let free = area(500, 500, 3_000, 6_000);
        let mut zoomed = Transform::IDENTITY;
        zoomed.zoom = 15_000;
        zoomed.x = 1_000;
        for (fit, ar, aspect, t) in [
            (Fit::Contain, Some(a), 160.0 / 73.0, Transform::IDENTITY),
            (Fit::Cover, Some(free), 160.0 / 73.0, Transform::IDENTITY),
            (Fit::Cover, Some(a), 160.0 / 73.0, zoomed),
            (Fit::Cover, Some(free), 0.5, Transform::IDENTITY),
        ] {
            let c = thumb_crop_transformed(thumb, Quarter::None, ar, fit, aspect, &t);
            within_a_pixel(
                shown(&c, thumb),
                expected(thumb, fit, ar, aspect, &t),
                thumb,
            );
        }
    }

    #[test]
    fn a_contain_card_with_an_area_letterboxes_only_the_area() {
        // 256x144 picture, the right half as area (aspect 128:144) in a square card.
        let a = area(5_000, 0, 5_000, 10_000);
        let c = thumb_crop((256, 144), Quarter::None, Some(a), Fit::Contain, 1.0);
        assert_eq!((c.clip_x, c.clip_width), (128, 128));
        assert_eq!((c.clip_y, c.clip_height), (0, 144));
        assert!(near(c.width, 128.0 / 144.0) && near(c.height, 1.0), "{c:?}");
    }
}
