//! Drawing a picture into an arbitrary rectangle of a frame.
//!
//! Fit, cover, Ken Burns and the zoom transition are all "put this picture
//! at this (possibly larger than the frame, possibly off-screen) rectangle".
//! Only the visible part of the source is resampled, so zooming into a
//! large photo costs the same as drawing it at frame size.

use fast_image_resize as fr;

use clipforge_core::transform::Placement;

use crate::frame::Frame;
use crate::source::SourceImage;

/// Rectangle in frame pixels with fractional precision.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct RectF {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl RectF {
    /// Scales the rectangle by `factor` around the centre of a `w × h`
    /// frame and moves it by (`dx`, `dy`) pixels.
    #[must_use]
    pub fn zoomed(self, factor: f64, dx: f64, dy: f64, frame_w: u32, frame_h: u32) -> RectF {
        let cx = f64::from(frame_w) / 2.0;
        let cy = f64::from(frame_h) / 2.0;
        RectF {
            x: cx + (self.x - cx) * factor + dx,
            y: cy + (self.y - cy) * factor + dy,
            width: self.width * factor,
            height: self.height * factor,
        }
    }
}

/// Resampling quality.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Filter {
    /// Bilinear: fast, used for the preview.
    Fast,
    /// Lanczos3: sharp, used for export.
    Sharp,
}

impl Filter {
    fn fr(self) -> fr::FilterType {
        match self {
            Filter::Fast => fr::FilterType::Bilinear,
            Filter::Sharp => fr::FilterType::Lanczos3,
        }
    }
}

/// Draws `src` so that it covers `rect` in `frame`, clipped to the frame.
/// Pixels of the frame outside `rect` are left untouched.
pub fn draw(frame: &mut Frame, src: &SourceImage, rect: RectF, filter: Filter) {
    let whole = RectF {
        x: 0.0,
        y: 0.0,
        width: f64::from(frame.width),
        height: f64::from(frame.height),
    };
    draw_in(frame, src, rect, whole, filter);
}

/// [`draw`] clipped to `clip` (frame pixels) as well: a collage cell.
pub fn draw_in(frame: &mut Frame, src: &SourceImage, rect: RectF, clip: RectF, filter: Filter) {
    if src.width == 0 || src.height == 0 || rect.width <= 0.0 || rect.height <= 0.0 {
        return;
    }
    let fw = f64::from(frame.width).min(clip.x + clip.width);
    let fh = f64::from(frame.height).min(clip.y + clip.height);
    // Visible destination region, snapped to whole pixels.
    let x0 = rect.x.max(clip.x.max(0.0)).round();
    let y0 = rect.y.max(clip.y.max(0.0)).round();
    let x1 = (rect.x + rect.width).min(fw).round();
    let y1 = (rect.y + rect.height).min(fh).round();
    if x1 <= x0 || y1 <= y0 {
        return;
    }
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let (dw, dh) = ((x1 - x0) as u32, (y1 - y0) as u32);
    // Matching source region.
    let sx = f64::from(src.width) / rect.width;
    let sy = f64::from(src.height) / rect.height;
    let crop_x = ((x0 - rect.x) * sx).clamp(0.0, f64::from(src.width));
    let crop_y = ((y0 - rect.y) * sy).clamp(0.0, f64::from(src.height));
    let crop_w = (f64::from(dw) * sx).min(f64::from(src.width) - crop_x);
    let crop_h = (f64::from(dh) * sy).min(f64::from(src.height) - crop_y);
    if crop_w <= 0.0 || crop_h <= 0.0 {
        return;
    }
    // Exact 1:1 copy needs no resampler.
    let one_to_one = (crop_w - f64::from(dw)).abs() < 1e-9 && (crop_h - f64::from(dh)).abs() < 1e-9;
    let scaled = if one_to_one && crop_x.fract() == 0.0 && crop_y.fract() == 0.0 {
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        copy_region(src, crop_x as u32, crop_y as u32, dw, dh)
    } else {
        match resample(src, (crop_x, crop_y, crop_w, crop_h), dw, dh, filter) {
            Some(f) => f,
            None => return,
        }
    };
    #[allow(clippy::cast_possible_truncation)]
    frame.blit(&scaled, x0 as i64, y0 as i64);
}

/// Draws the `p.src` part of `src` into the turned rectangle `p.dst`
/// (pixels whose centres fall inside it, bilinear for `Fast`, the same
/// sampling for `Sharp` when turned), leaving every other pixel untouched.
/// Unturned placements crop the source and reuse [`draw`], so export keeps
/// its Lanczos resampling there.
pub fn draw_placed(frame: &mut Frame, src: &SourceImage, p: Placement, filter: Filter) {
    let whole = RectF {
        x: 0.0,
        y: 0.0,
        width: f64::from(frame.width),
        height: f64::from(frame.height),
    };
    draw_placed_clipped(frame, src, p, whole, filter);
}

/// [`draw_placed`] that touches only the pixels inside `clip` (frame
/// pixels): a collage cell.
pub fn draw_placed_clipped(
    frame: &mut Frame,
    src: &SourceImage,
    p: Placement,
    clip: RectF,
    filter: Filter,
) {
    if src.width == 0 || src.height == 0 || p.dst.width <= 0.0 || p.dst.height <= 0.0 {
        return;
    }
    if p.src.width <= 0.0 || p.src.height <= 0.0 {
        return;
    }
    let rect = RectF {
        x: p.dst.x,
        y: p.dst.y,
        width: p.dst.width,
        height: p.dst.height,
    };
    if p.rotation == 0.0 {
        let (sw, sh) = (f64::from(src.width), f64::from(src.height));
        if p.src.x == 0.0 && p.src.y == 0.0 && p.src.width == 1.0 && p.src.height == 1.0 {
            draw_in(frame, src, rect, clip, filter);
            return;
        }
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let (x0, y0, x1, y1) = (
            ((p.src.x * sw).round() as u32).min(src.width - 1),
            ((p.src.y * sh).round() as u32).min(src.height - 1),
            (((p.src.x + p.src.width) * sw).round() as u32).min(src.width),
            (((p.src.y + p.src.height) * sh).round() as u32).min(src.height),
        );
        let (x1, y1) = (x1.max(x0 + 1), y1.max(y0 + 1));
        let part = copy_region(src, x0, y0, x1 - x0, y1 - y0);
        draw_in(frame, &as_source(&part), rect, clip, filter);
        return;
    }
    let (fw, fh) = (i64::from(frame.width), i64::from(frame.height));
    let (clip_x1, clip_y1) = (clip.x + clip.width, clip.y + clip.height);
    let (cx, cy) = (rect.x + rect.width / 2.0, rect.y + rect.height / 2.0);
    let (sin, cos) = p.rotation.sin_cos();
    let (hw, hh) = (rect.width / 2.0, rect.height / 2.0);
    let ex = hw * cos.abs() + hh * sin.abs();
    let ey = hw * sin.abs() + hh * cos.abs();
    #[allow(clippy::cast_possible_truncation)]
    let (x0, y0, x1, y1) = (
        ((cx - ex).floor().max(clip.x.max(0.0).floor()) as i64).min(fw),
        ((cy - ey).floor().max(clip.y.max(0.0).floor()) as i64).min(fh),
        (((cx + ex).ceil().max(0.0)) as i64).min(fw),
        (((cy + ey).ceil().max(0.0)) as i64).min(fh),
    );
    let (sw, sh) = (f64::from(src.width), f64::from(src.height));
    let ku = p.src.width * sw / rect.width;
    let kv = p.src.height * sh / rect.height;
    let (u0, v0) = (p.src.x * sw, p.src.y * sh);
    let stride = frame.width as usize * 4;
    for y in y0..y1 {
        let py = y as f64 + 0.5;
        if py < clip.y || py >= clip_y1 {
            continue;
        }
        #[allow(clippy::cast_sign_loss)]
        let row = &mut frame.rgba[y as usize * stride..(y as usize + 1) * stride];
        for x in x0..x1 {
            let px = x as f64 + 0.5;
            if px < clip.x || px >= clip_x1 {
                continue;
            }
            // Turn back to find the point in the unturned rectangle.
            let (dx, dy) = (px - cx, py - cy);
            let qx = cx + dx * cos + dy * sin;
            let qy = cy - dx * sin + dy * cos;
            if qx < rect.x || qx >= rect.x + rect.width || qy < rect.y || qy >= rect.y + rect.height
            {
                continue;
            }
            let u = u0 + (qx - rect.x) * ku - 0.5;
            let v = v0 + (qy - rect.y) * kv - 0.5;
            #[allow(clippy::cast_sign_loss)]
            let i = x as usize * 4;
            row[i..i + 4].copy_from_slice(&bilinear(src, u, v));
        }
    }
}

/// Bilinear sample at pixel-centre coordinates (`0.0` = the first pixel's
/// centre), clamped to the edge. Opaque.
fn bilinear(src: &SourceImage, u: f64, v: f64) -> [u8; 4] {
    let u = u.clamp(0.0, f64::from(src.width - 1));
    let v = v.clamp(0.0, f64::from(src.height - 1));
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let (ix, iy) = (u as usize, v as usize);
    let (fx, fy) = (u - ix as f64, v - iy as f64);
    let w = src.width as usize;
    let x1 = (ix + 1).min(w - 1);
    let y1 = (iy + 1).min(src.height as usize - 1);
    let at = |x: usize, y: usize, c: usize| f64::from(src.rgba[(y * w + x) * 4 + c]);
    let mut out = [0, 0, 0, 255];
    for (c, o) in out.iter_mut().take(3).enumerate() {
        let top = at(ix, iy, c) * (1.0 - fx) + at(x1, iy, c) * fx;
        let bottom = at(ix, y1, c) * (1.0 - fx) + at(x1, y1, c) * fx;
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        {
            *o = (top * (1.0 - fy) + bottom * fy).round() as u8;
        }
    }
    out
}

/// Fills `rect` (whole pixels, clipped to the frame) with a colour.
pub fn fill(frame: &mut Frame, rect: RectF, rgb: [u8; 3]) {
    let fw = f64::from(frame.width);
    let fh = f64::from(frame.height);
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let (x0, y0, x1, y1) = (
        rect.x.clamp(0.0, fw).round() as usize,
        rect.y.clamp(0.0, fh).round() as usize,
        (rect.x + rect.width).clamp(0.0, fw).round() as usize,
        (rect.y + rect.height).clamp(0.0, fh).round() as usize,
    );
    let w = frame.width as usize;
    for y in y0..y1 {
        for px in frame.rgba[(y * w + x0) * 4..(y * w + x1) * 4]
            .as_chunks_mut::<4>()
            .0
        {
            *px = [rgb[0], rgb[1], rgb[2], 255];
        }
    }
}

fn copy_region(src: &SourceImage, x: u32, y: u32, w: u32, h: u32) -> Frame {
    let mut rgba = Vec::with_capacity((w * h * 4) as usize);
    for row in y..y + h {
        let start = ((row * src.width + x) * 4) as usize;
        rgba.extend_from_slice(&src.rgba[start..start + (w * 4) as usize]);
    }
    Frame {
        width: w,
        height: h,
        rgba,
    }
}

fn resample(
    src: &SourceImage,
    crop: (f64, f64, f64, f64),
    w: u32,
    h: u32,
    filter: Filter,
) -> Option<Frame> {
    let src_img =
        fr::images::ImageRef::new(src.width, src.height, &src.rgba, fr::PixelType::U8x4).ok()?;
    let mut dst = fr::images::Image::new(w, h, fr::PixelType::U8x4);
    let options = fr::ResizeOptions::new()
        .resize_alg(fr::ResizeAlg::Convolution(filter.fr()))
        .crop(crop.0, crop.1, crop.2, crop.3);
    fr::Resizer::new()
        .resize(&src_img, &mut dst, &options)
        .ok()?;
    let mut rgba = dst.into_vec();
    for px in rgba.as_chunks_mut::<4>().0 {
        px[3] = 255;
    }
    Some(Frame {
        width: w,
        height: h,
        rgba,
    })
}

/// Wraps a frame as a source image (for drawing a rendered frame scaled).
#[must_use]
pub fn as_source(frame: &Frame) -> SourceImage {
    SourceImage {
        width: frame.width,
        height: frame.height,
        rgba: std::sync::Arc::new(frame.rgba.clone()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use clipforge_core::transform::Area;

    /// 4 × 2 source: left half red, right half blue.
    fn halves() -> SourceImage {
        let mut rgba = Vec::new();
        for _y in 0..2 {
            for x in 0..4 {
                rgba.extend_from_slice(if x < 2 {
                    &[255, 0, 0, 255]
                } else {
                    &[0, 0, 255, 255]
                });
            }
        }
        SourceImage {
            width: 4,
            height: 2,
            rgba: std::sync::Arc::new(rgba),
        }
    }

    fn rgb(f: &Frame, x: u32, y: u32) -> [u8; 3] {
        let p = f.pixel(x, y);
        [p[0], p[1], p[2]]
    }

    #[test]
    fn drawing_into_a_cell_leaves_the_rest_of_the_frame_alone() {
        let mut f = Frame::black(10, 4);
        let cell = RectF {
            x: 2.0,
            y: 0.0,
            width: 4.0,
            height: 4.0,
        };
        // The picture is far larger than the cell.
        let big = RectF {
            x: -20.0,
            y: -20.0,
            width: 60.0,
            height: 60.0,
        };
        draw_in(&mut f, &halves(), big, cell, Filter::Fast);
        assert_eq!(rgb(&f, 1, 1), [0, 0, 0]);
        assert_ne!(rgb(&f, 2, 1), [0, 0, 0]);
        assert_ne!(rgb(&f, 5, 1), [0, 0, 0]);
        assert_eq!(rgb(&f, 6, 1), [0, 0, 0]);
        fill(&mut f, cell, [9, 8, 7]);
        assert_eq!(rgb(&f, 3, 3), [9, 8, 7]);
        assert_eq!(rgb(&f, 7, 3), [0, 0, 0]);
    }

    #[test]
    fn one_to_one_draw_copies_exactly() {
        let mut f = Frame::black(4, 2);
        draw(
            &mut f,
            &halves(),
            RectF {
                x: 0.0,
                y: 0.0,
                width: 4.0,
                height: 2.0,
            },
            Filter::Sharp,
        );
        assert_eq!(rgb(&f, 0, 0), [255, 0, 0]);
        assert_eq!(rgb(&f, 3, 1), [0, 0, 255]);
    }

    #[test]
    fn offscreen_parts_are_clipped_and_the_rest_untouched() {
        let mut f = Frame::solid(8, 4, [0, 255, 0]);
        // Double size, shifted left by 4 px: only the red half's right part and the blue half show.
        draw(
            &mut f,
            &halves(),
            RectF {
                x: -4.0,
                y: 0.0,
                width: 8.0,
                height: 4.0,
            },
            Filter::Fast,
        );
        assert_eq!(
            rgb(&f, 2, 0),
            [0, 0, 255],
            "the blue half now fills the left"
        );
        assert_eq!(rgb(&f, 5, 2), [0, 255, 0], "outside the rect stays green");
        let mut g = Frame::solid(8, 4, [0, 255, 0]);
        draw(
            &mut g,
            &halves(),
            RectF {
                x: 20.0,
                y: 0.0,
                width: 8.0,
                height: 4.0,
            },
            Filter::Fast,
        );
        assert_eq!(
            g,
            Frame::solid(8, 4, [0, 255, 0]),
            "fully off-screen draws nothing"
        );
    }

    #[test]
    fn zoomed_scales_around_the_frame_centre() {
        let r = RectF {
            x: 0.0,
            y: 0.0,
            width: 100.0,
            height: 50.0,
        };
        let z = r.zoomed(2.0, 0.0, 0.0, 100, 50);
        assert_eq!(
            z,
            RectF {
                x: -50.0,
                y: -25.0,
                width: 200.0,
                height: 100.0
            }
        );
        let m = r.zoomed(1.0, 10.0, -5.0, 100, 50);
        assert_eq!((m.x, m.y), (10.0, -5.0));
    }

    #[test]
    fn degenerate_inputs_are_ignored() {
        let mut f = Frame::black(2, 2);
        draw(
            &mut f,
            &halves(),
            RectF {
                x: 0.0,
                y: 0.0,
                width: 0.0,
                height: 2.0,
            },
            Filter::Fast,
        );
        assert_eq!(f, Frame::black(2, 2));
        let empty = SourceImage {
            width: 0,
            height: 0,
            rgba: std::sync::Arc::new(Vec::new()),
        };
        draw(
            &mut f,
            &empty,
            RectF {
                x: 0.0,
                y: 0.0,
                width: 2.0,
                height: 2.0,
            },
            Filter::Fast,
        );
        assert_eq!(f, Frame::black(2, 2));
    }

    fn area(x: f64, y: f64, width: f64, height: f64) -> Area {
        Area {
            x,
            y,
            width,
            height,
        }
    }

    fn whole() -> Area {
        area(0.0, 0.0, 1.0, 1.0)
    }

    #[test]
    fn unturned_placement_draws_the_cropped_part_stretched() {
        let mut f = Frame::black(8, 4);
        // Right half of the source (blue) into the left half of the frame.
        let p = Placement {
            dst: area(0.0, 0.0, 4.0, 4.0),
            src: area(0.5, 0.0, 0.5, 1.0),
            rotation: 0.0,
        };
        draw_placed(&mut f, &halves(), p, Filter::Fast);
        assert_eq!(rgb(&f, 1, 1), [0, 0, 255]);
        assert_eq!(rgb(&f, 6, 1), [0, 0, 0], "outside dst untouched");
    }

    #[test]
    fn turned_placement_covers_only_the_turned_rectangle() {
        let mut f = Frame::black(20, 20);
        let p = Placement {
            dst: area(5.0, 7.0, 10.0, 6.0),
            src: whole(),
            rotation: std::f64::consts::FRAC_PI_2,
        };
        draw_placed(&mut f, &halves(), p, Filter::Fast);
        // Quarter turn: now 6 wide, 10 tall about (10, 10). The source's
        // left (red) half ends up at the top.
        assert_eq!(rgb(&f, 10, 6), [255, 0, 0]);
        assert_eq!(rgb(&f, 10, 14), [0, 0, 255]);
        assert_eq!(rgb(&f, 4, 10), [0, 0, 0], "left of the turned picture");
        assert_eq!(rgb(&f, 16, 10), [0, 0, 0]);
        assert_eq!(rgb(&f, 10, 3), [0, 0, 0], "above it");
    }

    #[test]
    fn turned_placement_clips_at_the_frame_edges() {
        let mut f = Frame::black(10, 10);
        let p = Placement {
            dst: area(-20.0, -20.0, 60.0, 60.0),
            src: whole(),
            rotation: 0.7,
        };
        draw_placed(&mut f, &halves(), p, Filter::Sharp);
        assert_ne!(rgb(&f, 0, 0), [0, 0, 0]);
        assert_ne!(rgb(&f, 9, 9), [0, 0, 0]);
    }
}
