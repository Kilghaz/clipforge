//! Entrance and exit motions of text items: where the rendered block (or
//! its letters, words or lines) goes at one instant, and how it is drawn
//! over a frame on the CPU.
//!
//! A motion is a pure function of the item and the time. The result is a
//! [`TextDraw`]: one or more [`TextPiece`]s, each a part of the block image
//! drawn into a (possibly rotated) rectangle with an opacity and a clip, and
//! optionally a [`TextEffect`] (blur, glitch) applied to the image first.
//! Both compositors draw exactly these pieces, so preview and export match.
//! Exits are entrances played backwards: the exit progress runs from 1 to 0.

use std::f64::consts::TAU;

use clipforge_core::text::{TextItem, TextMotion};

use crate::draw::RectF;
use crate::frame::Frame;
use crate::text::{TextImage, box_rect};

/// One part of a text image and where it goes.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct TextPiece {
    /// Part of the image, image pixels.
    pub src: RectF,
    /// Destination before rotation, frame pixels.
    pub dst: RectF,
    /// Clockwise turn around the centre of `dst`, radians.
    pub rotation: f64,
    pub alpha: f32,
    /// Only this part of the frame shows the piece, frame pixels.
    pub clip: Option<RectF>,
}

impl TextPiece {
    /// The whole image into `dst`.
    #[must_use]
    pub fn whole(img: &TextImage, dst: RectF) -> TextPiece {
        TextPiece {
            src: RectF {
                x: 0.0,
                y: 0.0,
                width: f64::from(img.width),
                height: f64::from(img.height),
            },
            dst,
            rotation: 0.0,
            alpha: 1.0,
            clip: None,
        }
    }

    /// Whether the piece is the whole image, unrotated (drawn as before
    /// pieces existed, edge pixels included).
    #[must_use]
    pub fn is_whole(&self, img: &TextImage) -> bool {
        self.rotation == 0.0
            && self.src.x == 0.0
            && self.src.y == 0.0
            && self.src.width == f64::from(img.width)
            && self.src.height == f64::from(img.height)
    }

    fn scale_about(&mut self, cx: f64, cy: f64, sx: f64, sy: f64) {
        self.dst = RectF {
            x: cx + (self.dst.x - cx) * sx,
            y: cy + (self.dst.y - cy) * sy,
            width: self.dst.width * sx,
            height: self.dst.height * sy,
        };
    }
}

/// A change to the whole block image before it is drawn. Values are
/// integers so equal effects reuse one image.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum TextEffect {
    /// Box blur of this radius (pixels).
    Blur { radius: u32 },
    /// Colour channels `shift` pixels apart and horizontal slices moved by
    /// up to `shift`, laid out by `step`.
    Glitch { step: u32, shift: u32 },
}

/// The background box drawn on its own (letter / word / line motions
/// move the glyphs over it).
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct BoxDraw {
    /// Frame pixels; pixel centres inside are covered.
    pub dst: RectF,
    /// Straight-alpha RGBA.
    pub colour: [u8; 4],
    pub alpha: f32,
    pub clip: Option<RectF>,
}

/// How a text is drawn at one instant.
#[derive(Clone, Debug, PartialEq)]
pub struct TextDraw {
    /// Drawn in order.
    pub pieces: Vec<TextPiece>,
    /// Applied to the image first (see [`apply_effect`]).
    pub effect: Option<TextEffect>,
    /// With a box: the box is drawn first and the pieces come from the
    /// glyph layer ([`TextDraw::source`]).
    pub backdrop: Option<BoxDraw>,
}

impl TextDraw {
    /// The image the pieces sample: the glyphs alone when the box is drawn
    /// separately, else the whole block.
    #[must_use]
    pub fn source<'a>(&self, img: &'a std::sync::Arc<TextImage>) -> &'a std::sync::Arc<TextImage> {
        match (&self.backdrop, &img.backdrop) {
            (Some(_), Some(b)) => &b.glyphs,
            _ => img,
        }
    }
}

/// Smoothstep, as for clip transitions.
fn ease(p: f32) -> f32 {
    let p = p.clamp(0.0, 1.0);
    p * p * (3.0 - 2.0 * p)
}

/// Quadratic ease-out.
fn ease_out(p: f64) -> f64 {
    let p = p.clamp(0.0, 1.0);
    1.0 - (1.0 - p) * (1.0 - p)
}

/// Pop scale: grows from 0 past 110 %, settles at 100 %.
fn pop_scale(p: f64) -> f64 {
    if p < 0.6 {
        1.1 * ease_out(p / 0.6)
    } else {
        1.1 - 0.1 * f64::from(ease(((p - 0.6) / 0.4) as f32))
    }
}

/// A fall that lands at 1 and bounces twice (heights 25 % and 8 %), with
/// the timing of a ball.
fn bounce(p: f64) -> f64 {
    const HEIGHTS: [f64; 2] = [0.25, 0.08];
    let fall = 1.0 / (1.0 + 2.0 * HEIGHTS[0].sqrt() + 2.0 * HEIGHTS[1].sqrt());
    if p < fall {
        let x = p / fall;
        return x * x;
    }
    let mut t0 = fall;
    for h in HEIGHTS {
        let half = fall * h.sqrt();
        if p < t0 + 2.0 * half {
            let x = (p - t0 - half) / half;
            return 1.0 - h * (1.0 - x * x);
        }
        t0 += 2.0 * half;
    }
    1.0
}

/// Horizontal scale of the stretch: 180 % wide, springs past 100 % and
/// settles.
fn stretch(p: f64) -> f64 {
    let p = p.clamp(0.0, 1.0);
    1.0 + 0.8 * (1.0 - p).powi(3) * (3.0 * std::f64::consts::PI * p).cos()
}

/// A well-mixed 64-bit hash (splitmix64), for patterns that look random
/// but are the same on every run.
fn hash(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}

/// Flicker: off at the start, irregularly on and off (more often on as it
/// goes), on for the last fifth.
fn flicker_on(p: f32) -> bool {
    if p >= 0.8 {
        return true;
    }
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let step = (p.max(0.0) * 20.0) as u64;
    if step == 0 {
        return false;
    }
    // Chance of "on" grows from 30 % to 90 %.
    let chance = 30 + step.min(16) * 60 / 16;
    hash(step) % 100 < chance
}

/// Applies the item's entrance and exit at `t`. `None` when the item is
/// not visible.
#[must_use]
#[allow(clippy::too_many_lines)]
pub fn text_draw(
    item: &TextItem,
    img: &TextImage,
    t: clipforge_core::Ticks,
    (w, h): (u32, u32),
) -> Option<TextDraw> {
    if !item.visible_at(t) {
        return None;
    }
    let phase = item.phase_at(t);
    let rest = img.rect(item, (w, h));
    let bx = box_rect(item, img, (w, h));
    let (cx, cy) = (bx.x + bx.width / 2.0, bx.y + bx.height / 2.0);
    let short = f64::from(w.min(h));
    let mut draw = TextPiece::whole(img, rest);
    let mut effect = None;
    let mut stagger = None;
    // Slides travel 8 % of the short side.
    let dist = short * 0.08;
    for (kind, p, entering) in [
        (phase.enter.0, phase.enter.1, true),
        (phase.exit.0, phase.exit.1, false),
    ] {
        if p >= 1.0 {
            continue;
        }
        let e = ease(p);
        let ef = f64::from(e);
        let pf = f64::from(p);
        let away = f64::from(1.0 - e) * dist;
        // Entering moves *towards* the named direction and arrives; exiting
        // continues in the named direction and leaves.
        let sign = if entering { 1.0 } else { -1.0 };
        match kind {
            TextMotion::Cut => {}
            TextMotion::Fade => draw.alpha *= e,
            TextMotion::SlideLeft => {
                draw.dst.x += sign * away;
                draw.alpha *= e;
            }
            TextMotion::SlideRight => {
                draw.dst.x -= sign * away;
                draw.alpha *= e;
            }
            TextMotion::SlideUp => {
                draw.dst.y += sign * away;
                draw.alpha *= e;
            }
            TextMotion::SlideDown => {
                draw.dst.y -= sign * away;
                draw.alpha *= e;
            }
            TextMotion::WipeLeft
            | TextMotion::WipeRight
            | TextMotion::WipeUp
            | TextMotion::WipeDown => {
                // The visible part of the block grows (entering) or shrinks
                // (exiting) with the edge moving in the named direction.
                let full = rest;
                let f = ef;
                let c = match (kind, entering) {
                    (TextMotion::WipeLeft, true) | (TextMotion::WipeRight, false) => RectF {
                        x: full.x + full.width * (1.0 - f),
                        width: full.width * f,
                        ..full
                    },
                    (TextMotion::WipeRight, true) | (TextMotion::WipeLeft, false) => RectF {
                        width: full.width * f,
                        ..full
                    },
                    (TextMotion::WipeUp, true) | (TextMotion::WipeDown, false) => RectF {
                        y: full.y + full.height * (1.0 - f),
                        height: full.height * f,
                        ..full
                    },
                    _ => RectF {
                        height: full.height * f,
                        ..full
                    },
                };
                draw.clip = Some(match draw.clip {
                    Some(prev) => intersect(prev, c),
                    None => c,
                });
            }
            TextMotion::Zoom => {
                let s = 0.7 + 0.3 * ef;
                draw.scale_about(cx, cy, s, s);
                draw.alpha *= e;
            }
            TextMotion::ZoomOut => {
                let s = 1.5 - 0.5 * ef;
                draw.scale_about(cx, cy, s, s);
                draw.alpha *= e;
            }
            TextMotion::Pop => {
                let s = pop_scale(pf);
                draw.scale_about(cx, cy, s, s);
                draw.alpha *= (p / 0.3).min(1.0);
            }
            TextMotion::Bounce => {
                draw.dst.y -= (1.0 - bounce(pf)) * short * 0.15;
                draw.alpha *= (p / 0.15).min(1.0);
            }
            TextMotion::Drop => {
                draw.dst.y -= (1.0 - ease_out(pf)) * short * 0.05;
                draw.alpha *= e;
            }
            TextMotion::Rise => {
                draw.dst.y += (1.0 - ease_out(pf)) * short * 0.05;
                draw.alpha *= e;
            }
            TextMotion::Spin => {
                let s = 0.1 + 0.9 * ef;
                draw.scale_about(cx, cy, s, s);
                draw.rotation += (ef - 1.0) * TAU;
                draw.alpha *= e;
            }
            TextMotion::Stretch => {
                draw.scale_about(cx, cy, stretch(pf), 1.0);
                draw.alpha *= ease((p / 0.4).min(1.0));
            }
            TextMotion::Blur => {
                #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                let radius = ((1.0 - ef) * short * 0.025).round() as u32;
                if radius > 0 {
                    effect = Some(TextEffect::Blur { radius });
                }
                draw.alpha *= e;
            }
            TextMotion::Flicker => {
                if !flicker_on(p) {
                    draw.alpha = 0.0;
                }
            }
            TextMotion::Glitch => {
                // Jumps 16 times over the animation and is clean for the
                // last 15 %; weaker as it settles.
                #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                let step = (p.max(0.0) * 16.0) as u32;
                if step < 14 {
                    let strength = 1.0 - f64::from(step) / 14.0;
                    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                    let shift = (strength * short * 0.02).round().max(1.0) as u32;
                    effect = Some(TextEffect::Glitch { step, shift });
                }
                draw.alpha *= (p / 0.2).min(1.0);
            }
            TextMotion::Typewriter
            | TextMotion::LetterByLetter
            | TextMotion::LetterPop
            | TextMotion::WordByWord
            | TextMotion::LineByLine => stagger = Some((kind, p)),
        }
    }
    let (pieces, backdrop) = match stagger {
        Some((kind, p)) => {
            // The box fades in over the first 30 % while the glyphs go.
            let backdrop = img.backdrop.as_ref().map(|b| {
                let k = draw.dst.width / f64::from(img.width);
                BoxDraw {
                    dst: RectF {
                        x: draw.dst.x + f64::from(b.x0) * k,
                        y: draw.dst.y + f64::from(b.y0) * k,
                        width: f64::from(b.x1.saturating_sub(b.x0)) * k,
                        height: f64::from(b.y1.saturating_sub(b.y0)) * k,
                    },
                    colour: b.colour,
                    alpha: draw.alpha * ease(p / 0.3),
                    clip: draw.clip,
                }
            });
            (staggered(img, &draw, kind, p), backdrop)
        }
        None => (vec![draw], None),
    };
    Some(TextDraw {
        pieces,
        effect,
        backdrop,
    })
}

/// One letter (or space) of the image partition.
struct Cell {
    line: usize,
    x0: f64,
    x1: f64,
    unit: usize,
}

/// The letter / word / line motions: the image cut into cells that cover
/// it exactly (line bands, split at letter edges), each moving with its
/// unit. Units start one after another over the animation; fully shown
/// neighbours are merged into one piece.
#[allow(clippy::cast_precision_loss)]
fn staggered(img: &TextImage, base: &TextPiece, kind: TextMotion, p: f32) -> Vec<TextPiece> {
    let (iw, ih) = (f64::from(img.width), f64::from(img.height));
    // Line bands: the first reaches the top of the image, the last the
    // bottom; each ends where the next begins.
    let n_lines = img.lines.len();
    let bands: Vec<(f64, f64)> = (0..n_lines)
        .map(|i| {
            let top = if i == 0 {
                0.0
            } else {
                f64::from(img.lines[i].top)
            };
            let bottom = if i + 1 == n_lines {
                ih
            } else {
                f64::from(img.lines[i + 1].top)
            };
            (top, bottom.max(top))
        })
        .collect();
    let mut cells = Vec::new();
    let (mut letters, mut words) = (0usize, 0usize);
    for (li, line) in img.lines.iter().enumerate() {
        let mut in_word = false;
        let n = line.cells.len();
        if n == 0 {
            let unit = match kind {
                TextMotion::LineByLine => li,
                TextMotion::WordByWord => words.saturating_sub(1),
                _ => letters.saturating_sub(1),
            };
            cells.push(Cell {
                line: li,
                x0: 0.0,
                x1: iw,
                unit,
            });
            continue;
        }
        // Units are numbered in reading order (right to left in Hebrew or
        // Arabic), the cells stay in their left-to-right places.
        let mut reading: Vec<usize> = (0..n).collect();
        reading.sort_by_key(|&ci| (line.cells[ci].source, ci));
        let mut unit_of = vec![0usize; n];
        for &ci in &reading {
            let c = &line.cells[ci];
            if !c.space {
                letters += 1;
                if !in_word {
                    words += 1;
                }
            }
            in_word = !c.space;
            unit_of[ci] = match kind {
                TextMotion::LineByLine => li,
                TextMotion::WordByWord => words.saturating_sub(1),
                _ => letters.saturating_sub(1),
            };
        }
        for (ci, c) in line.cells.iter().enumerate() {
            let x0 = if ci == 0 { 0.0 } else { f64::from(c.x0) };
            let x1 = if ci + 1 == n {
                iw
            } else {
                f64::from(line.cells[ci + 1].x0)
            };
            let unit = unit_of[ci];
            cells.push(Cell {
                line: li,
                x0,
                x1: x1.max(x0),
                unit,
            });
        }
    }
    let units = match kind {
        TextMotion::LineByLine => n_lines,
        TextMotion::WordByWord => words,
        _ => letters,
    }
    .max(1);
    if cells.is_empty() {
        return vec![*base];
    }
    // How far each unit has come (1 = in place).
    let n = units as f64;
    let pf = f64::from(p);
    let window = match kind {
        _ if units == 1 => 1.0,
        TextMotion::LineByLine => 0.6,
        TextMotion::WordByWord => (4.0 / n).min(0.6),
        _ => (6.0 / n).min(0.5),
    };
    let delay = if units > 1 {
        (1.0 - window) / (n - 1.0)
    } else {
        0.0
    };
    let shown = (pf * n).floor();
    let progress = |unit: usize| -> f64 {
        if kind == TextMotion::Typewriter {
            return if (unit as f64) < shown { 1.0 } else { 0.0 };
        }
        ((pf - unit as f64 * delay) / window).clamp(0.0, 1.0)
    };
    let k = base.dst.width / iw;
    let to_frame = |x0: f64, y0: f64, x1: f64, y1: f64| RectF {
        x: base.dst.x + x0 * k,
        y: base.dst.y + y0 * k,
        width: (x1 - x0) * k,
        height: (y1 - y0) * k,
    };
    let mut pieces: Vec<TextPiece> = Vec::new();
    // The run being merged: (line, x0, x1, unit or None when in place).
    let mut run: Option<(usize, f64, f64, Option<usize>)> = None;
    let flush = |run: (usize, f64, f64, Option<usize>), pieces: &mut Vec<TextPiece>| {
        let (line, x0, x1, unit) = run;
        let (y0, y1) = bands[line];
        let src = RectF {
            x: x0,
            y: y0,
            width: x1 - x0,
            height: y1 - y0,
        };
        let at_rest = to_frame(x0, y0, x1, y1);
        let mut piece = TextPiece {
            src,
            dst: at_rest,
            ..*base
        };
        if let Some(unit) = unit {
            let q = progress(unit);
            let e = f64::from(ease(q as f32));
            let (cx, cy) = (
                at_rest.x + at_rest.width / 2.0,
                at_rest.y + at_rest.height / 2.0,
            );
            match kind {
                TextMotion::LetterByLetter => {
                    piece.dst.y += (1.0 - e) * at_rest.height * 0.25;
                    piece.alpha *= e as f32;
                }
                TextMotion::LetterPop => {
                    let s = pop_scale(q);
                    piece.scale_about(cx, cy, s, s);
                    piece.alpha *= (q / 0.3).min(1.0) as f32;
                }
                TextMotion::WordByWord => piece.alpha *= e as f32,
                TextMotion::LineByLine => {
                    piece.dst.y += (1.0 - e) * at_rest.height;
                    piece.clip = Some(match base.clip {
                        Some(c) => intersect(c, at_rest),
                        None => at_rest,
                    });
                }
                // Typewriter: hidden units are left out below.
                _ => {}
            }
        }
        if piece.alpha > 0.0 && piece.dst.width > 0.0 && piece.dst.height > 0.0 {
            pieces.push(piece);
        }
    };
    for c in &cells {
        let q = progress(c.unit);
        if kind == TextMotion::Typewriter && q <= 0.0 {
            if let Some(r) = run.take() {
                flush(r, &mut pieces);
            }
            continue;
        }
        let unit = (q < 1.0).then_some(c.unit);
        match run.as_mut() {
            Some(r) if r.0 == c.line && r.3 == unit => r.2 = c.x1,
            _ => {
                if let Some(r) = run.take() {
                    flush(r, &mut pieces);
                }
                run = Some((c.line, c.x0, c.x1, unit));
            }
        }
    }
    if let Some(r) = run.take() {
        flush(r, &mut pieces);
    }
    pieces
}

pub(crate) fn intersect(a: RectF, b: RectF) -> RectF {
    let x0 = a.x.max(b.x);
    let y0 = a.y.max(b.y);
    let x1 = (a.x + a.width).min(b.x + b.width);
    let y1 = (a.y + a.height).min(b.y + b.height);
    RectF {
        x: x0,
        y: y0,
        width: (x1 - x0).max(0.0),
        height: (y1 - y0).max(0.0),
    }
}

/// The image an effect turns `img` into: larger by the room the effect
/// needs, with the text box at the same place relative to the centre.
#[must_use]
pub fn apply_effect(img: &TextImage, effect: TextEffect) -> TextImage {
    match effect {
        TextEffect::Blur { radius } => blur_image(img, radius),
        TextEffect::Glitch { step, shift } => glitch_image(img, step, shift),
    }
}

/// Adapts pieces made for `img` to the image an effect made from it
/// (`pad_x`, `pad_y` larger on each side): whole-image pieces grow with
/// the image, parts move with their pixels.
#[must_use]
pub fn pieces_for_effect(
    img: &TextImage,
    effected: &TextImage,
    pieces: &[TextPiece],
) -> Vec<TextPiece> {
    let pad_x = f64::from(effected.width.saturating_sub(img.width)) / 2.0;
    let pad_y = f64::from(effected.height.saturating_sub(img.height)) / 2.0;
    pieces
        .iter()
        .map(|p| {
            let mut out = *p;
            let full = p.src.x == 0.0
                && p.src.y == 0.0
                && p.src.width == f64::from(img.width)
                && p.src.height == f64::from(img.height);
            if full {
                let kx = p.dst.width / p.src.width;
                let ky = p.dst.height / p.src.height;
                out.src = RectF {
                    x: 0.0,
                    y: 0.0,
                    width: f64::from(effected.width),
                    height: f64::from(effected.height),
                };
                out.dst = RectF {
                    x: p.dst.x - pad_x * kx,
                    y: p.dst.y - pad_y * ky,
                    width: p.dst.width + 2.0 * pad_x * kx,
                    height: p.dst.height + 2.0 * pad_y * ky,
                };
            } else {
                out.src.x += pad_x;
                out.src.y += pad_y;
            }
            out
        })
        .collect()
}

/// Premultiplied RGBA as floats, padded by `px`, `py` transparent pixels.
#[allow(clippy::cast_precision_loss)]
fn premultiplied(img: &TextImage, px: u32, py: u32) -> (Vec<[f32; 4]>, u32, u32) {
    let (w, h) = (img.width + 2 * px, img.height + 2 * py);
    let mut out = vec![[0.0f32; 4]; (w * h) as usize];
    for y in 0..img.height {
        for x in 0..img.width {
            let i = ((y * img.width + x) * 4) as usize;
            let a = f32::from(img.rgba[i + 3]) / 255.0;
            out[((y + py) * w + x + px) as usize] = [
                f32::from(img.rgba[i]) * a,
                f32::from(img.rgba[i + 1]) * a,
                f32::from(img.rgba[i + 2]) * a,
                a,
            ];
        }
    }
    (out, w, h)
}

/// Back to straight-alpha RGBA bytes; transparent pixels carry `fill`.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn straight(
    px: &[[f32; 4]],
    w: u32,
    h: u32,
    img: &TextImage,
    pad: (u32, u32),
    fill: [u8; 3],
) -> TextImage {
    let mut rgba = Vec::with_capacity(px.len() * 4);
    for p in px {
        let a = p[3].clamp(0.0, 1.0);
        if a <= 1.0 / 512.0 {
            rgba.extend_from_slice(&[fill[0], fill[1], fill[2], 0]);
            continue;
        }
        for c in &p[..3] {
            rgba.push((c / a).round().clamp(0.0, 255.0) as u8);
        }
        rgba.push((a * 255.0).round() as u8);
    }
    TextImage {
        width: w,
        height: h,
        rgba,
        box_x: img.box_x + pad.0,
        box_y: img.box_y + pad.1,
        box_width: img.box_width,
        box_height: img.box_height,
        lines: img
            .lines
            .iter()
            .map(|l| crate::text::TextLine {
                top: l.top + pad.1,
                bottom: l.bottom + pad.1,
                cells: l
                    .cells
                    .iter()
                    .map(|c| crate::text::TextCell {
                        x0: c.x0 + pad.0,
                        x1: c.x1 + pad.0,
                        space: c.space,
                        source: c.source,
                    })
                    .collect(),
            })
            .collect(),
        backdrop: None,
    }
}

/// The colour transparent pixels of `img` carry (the text colour).
fn fill_of(img: &TextImage) -> [u8; 3] {
    img.rgba
        .as_chunks::<4>()
        .0
        .first()
        .map_or([255, 255, 255], |p| [p[0], p[1], p[2]])
}

/// Two passes of a separable sliding box blur on premultiplied pixels.
#[allow(clippy::cast_precision_loss)]
fn blur_image(img: &TextImage, radius: u32) -> TextImage {
    let pad = radius * 2;
    let (mut px, w, h) = premultiplied(img, pad, pad);
    let (wu, hu, r) = (w as usize, h as usize, radius as usize);
    let span = (2 * r + 1) as f32;
    let mut line: Vec<[f32; 4]> = Vec::new();
    for _ in 0..2 {
        // Rows.
        for y in 0..hu {
            line.clear();
            line.extend_from_slice(&px[y * wu..(y + 1) * wu]);
            box_line(&line, |x, v| px[y * wu + x] = v, wu, r, span);
        }
        // Columns.
        for x in 0..wu {
            line.clear();
            line.extend((0..hu).map(|y| px[y * wu + x]));
            box_line(&line, |y, v| px[y * wu + x] = v, hu, r, span);
        }
    }
    straight(&px, w, h, img, (pad, pad), fill_of(img))
}

/// Box filter of one row or column (zeros outside), written via `put`.
fn box_line(src: &[[f32; 4]], mut put: impl FnMut(usize, [f32; 4]), n: usize, r: usize, span: f32) {
    let mut sum = [0.0f32; 4];
    for v in src.iter().take(r.min(n)) {
        for k in 0..4 {
            sum[k] += v[k];
        }
    }
    for i in 0..n {
        if let Some(v) = src.get(i + r) {
            for k in 0..4 {
                sum[k] += v[k];
            }
        }
        if i > r {
            let v = src[i - r - 1];
            for k in 0..4 {
                sum[k] -= v[k];
            }
        }
        put(i, sum.map(|s| (s / span).max(0.0)));
    }
}

/// Red and blue `shift / 2` pixels to either side of green, and a few
/// horizontal slices moved sideways by up to `shift`; the layout comes
/// from `step`.
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss
)]
fn glitch_image(img: &TextImage, step: u32, shift: u32) -> TextImage {
    let pad = shift * 2;
    let (px, w, h) = premultiplied(img, pad, 0);
    let (wi, hi) = (i64::from(w), i64::from(h));
    let split = i64::from(shift.div_ceil(2));
    // Slices of about a twelfth of the height.
    let slice = (hi / 12).max(1);
    let mut out = vec![[0.0f32; 4]; px.len()];
    let at = |x: i64, y: i64| -> [f32; 4] {
        if x < 0 || x >= wi {
            [0.0; 4]
        } else {
            px[(y * wi + x) as usize]
        }
    };
    for y in 0..hi {
        let s = (y / slice) as u64;
        let r = hash(u64::from(step) << 32 | s);
        // About a third of the slices jump.
        let dx = if r.is_multiple_of(3) {
            (((r >> 8) % (2 * u64::from(shift) + 1)) as i64) - i64::from(shift)
        } else {
            0
        };
        for x in 0..wi {
            let sx = x - dx;
            let red = at(sx - split, y);
            let green = at(sx, y);
            let blue = at(sx + split, y);
            // Each channel brings its own coverage; straight colour per
            // channel, alpha the strongest of the three.
            let a = red[3].max(green[3]).max(blue[3]);
            out[(y * wi + x) as usize] = [red[0], green[1], blue[2], a];
        }
    }
    straight(&out, w, h, img, (pad, 0), fill_of(img))
}

/// Draws a text image over a frame (CPU): the box when drawn on its own,
/// then every piece with bilinear sampling, straight-alpha "over".
pub fn draw_text(frame: &mut Frame, img: &std::sync::Arc<TextImage>, d: &TextDraw) {
    if let Some(b) = &d.backdrop {
        draw_box(frame, b);
    }
    let img = d.source(img);
    for piece in &d.pieces {
        if piece.is_whole(img) {
            draw_whole(frame, img, piece);
        } else {
            draw_piece(frame, img, piece);
        }
    }
}

/// A solid box: pixel centres inside it (and the clip) are covered.
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss
)]
fn draw_box(frame: &mut Frame, b: &BoxDraw) {
    let alpha = f32::from(b.colour[3]) / 255.0 * b.alpha;
    if alpha <= 0.0 {
        return;
    }
    let area = match b.clip {
        Some(c) => intersect(b.dst, c),
        None => b.dst,
    };
    let (fw, fh) = (f64::from(frame.width), f64::from(frame.height));
    // First and last pixel whose centre is inside.
    let x0 = (area.x - 0.5).ceil().clamp(0.0, fw) as u32;
    let y0 = (area.y - 0.5).ceil().clamp(0.0, fh) as u32;
    let x1 = (area.x + area.width - 0.5).ceil().clamp(0.0, fw) as u32;
    let y1 = (area.y + area.height - 0.5).ceil().clamp(0.0, fh) as u32;
    let s = [
        f32::from(b.colour[0]) * alpha,
        f32::from(b.colour[1]) * alpha,
        f32::from(b.colour[2]) * alpha,
        alpha,
    ];
    for y in y0..y1 {
        for x in x0..x1 {
            blend(frame, ((y * frame.width + x) * 4) as usize, s, 1.0);
        }
    }
}

/// Premultiplied bilinear sample at image position (`u`, `v`) (texel
/// centres at .5), clamped to the image edge.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn sample(img: &TextImage, u: f64, v: f64) -> [f32; 4] {
    let (iw, ih) = (i64::from(img.width), i64::from(img.height));
    let texel = |x: i64, y: i64| -> [f32; 4] {
        let x = x.clamp(0, iw - 1);
        let y = y.clamp(0, ih - 1);
        let i = ((y * iw + x) * 4) as usize;
        let a = f32::from(img.rgba[i + 3]) / 255.0;
        [
            f32::from(img.rgba[i]) * a,
            f32::from(img.rgba[i + 1]) * a,
            f32::from(img.rgba[i + 2]) * a,
            a,
        ]
    };
    let (ux, vy) = (u.floor(), v.floor());
    let (fx, fy) = ((u - ux) as f32, (v - vy) as f32);
    let (ix, iy) = (ux as i64, vy as i64);
    let q = [
        texel(ix, iy),
        texel(ix + 1, iy),
        texel(ix, iy + 1),
        texel(ix + 1, iy + 1),
    ];
    let mut s = [0.0f32; 4];
    for (k, v) in s.iter_mut().enumerate() {
        let top = q[0][k] + (q[1][k] - q[0][k]) * fx;
        let bottom = q[2][k] + (q[3][k] - q[2][k]) * fx;
        *v = top + (bottom - top) * fy;
    }
    s
}

/// "Over" of a premultiplied sample `s` times `alpha` onto frame pixel `di`.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn blend(frame: &mut Frame, di: usize, s: [f32; 4], alpha: f32) {
    let a = s[3] * alpha;
    if a <= 0.0 {
        return;
    }
    for (out, src) in frame.rgba[di..di + 3].iter_mut().zip(&s[..3]) {
        let blended = src * alpha + f32::from(*out) * (1.0 - a);
        *out = blended.round().clamp(0.0, 255.0) as u8;
    }
}

/// The whole image, unrotated: every pixel the destination touches
/// (limited to the clip by pixel centres).
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_possible_wrap,
    clippy::cast_precision_loss
)]
fn draw_whole(frame: &mut Frame, img: &TextImage, d: &TextPiece) {
    if d.alpha <= 0.0 || d.dst.width <= 0.0 || d.dst.height <= 0.0 {
        return;
    }
    let (fw, fh) = (i64::from(frame.width), i64::from(frame.height));
    let area = match d.clip {
        Some(c) => intersect(d.dst, c),
        None => d.dst,
    };
    let x0 = area.x.floor().max(0.0) as i64;
    let y0 = area.y.floor().max(0.0) as i64;
    let x1 = ((area.x + area.width).ceil() as i64).min(fw);
    let y1 = ((area.y + area.height).ceil() as i64).min(fh);
    let sx = f64::from(img.width) / d.dst.width;
    let sy = f64::from(img.height) / d.dst.height;
    for y in y0..y1 {
        let v = (y as f64 + 0.5 - d.dst.y) * sy - 0.5;
        for x in x0..x1 {
            // Hard wipe edge: pixel centres decide.
            if let Some(c) = d.clip {
                let px = x as f64 + 0.5;
                let py = y as f64 + 0.5;
                if px < c.x || px >= c.x + c.width || py < c.y || py >= c.y + c.height {
                    continue;
                }
            }
            let u = (x as f64 + 0.5 - d.dst.x) * sx - 0.5;
            blend(
                frame,
                ((y * fw + x) * 4) as usize,
                sample(img, u, v),
                d.alpha,
            );
        }
    }
}

/// A part of the image, possibly rotated: the pixels whose centres fall
/// inside the turned destination (as a GPU rasterises the quad).
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_possible_wrap,
    clippy::cast_precision_loss
)]
fn draw_piece(frame: &mut Frame, img: &TextImage, d: &TextPiece) {
    if d.alpha <= 0.0 || d.dst.width <= 0.0 || d.dst.height <= 0.0 {
        return;
    }
    let (fw, fh) = (i64::from(frame.width), i64::from(frame.height));
    let (cx, cy) = (d.dst.x + d.dst.width / 2.0, d.dst.y + d.dst.height / 2.0);
    let (sin, cos) = d.rotation.sin_cos();
    // Bounding box of the turned rectangle.
    let (hw, hh) = (d.dst.width / 2.0, d.dst.height / 2.0);
    let ex = hw * cos.abs() + hh * sin.abs();
    let ey = hw * sin.abs() + hh * cos.abs();
    let mut area = RectF {
        x: cx - ex,
        y: cy - ey,
        width: 2.0 * ex,
        height: 2.0 * ey,
    };
    if let Some(c) = d.clip {
        area = intersect(area, c);
    }
    let x0 = area.x.floor().max(0.0) as i64;
    let y0 = area.y.floor().max(0.0) as i64;
    let x1 = ((area.x + area.width).ceil() as i64).min(fw);
    let y1 = ((area.y + area.height).ceil() as i64).min(fh);
    let ku = d.src.width / d.dst.width;
    let kv = d.src.height / d.dst.height;
    for y in y0..y1 {
        let py = y as f64 + 0.5;
        for x in x0..x1 {
            let px = x as f64 + 0.5;
            if let Some(c) = d.clip
                && (px < c.x || px >= c.x + c.width || py < c.y || py >= c.y + c.height)
            {
                continue;
            }
            // Turn back by the rotation to find the point in `dst`.
            let (dx, dy) = (px - cx, py - cy);
            let qx = cx + dx * cos + dy * sin;
            let qy = cy - dx * sin + dy * cos;
            if qx < d.dst.x
                || qx >= d.dst.x + d.dst.width
                || qy < d.dst.y
                || qy >= d.dst.y + d.dst.height
            {
                continue;
            }
            let u = d.src.x + (qx - d.dst.x) * ku - 0.5;
            let v = d.src.y + (qy - d.dst.y) * kv - 0.5;
            blend(
                frame,
                ((y * fw + x) * 4) as usize,
                sample(img, u, v),
                d.alpha,
            );
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::float_cmp)]
mod tests {
    use super::*;
    use crate::text::TextRenderer;
    use clipforge_core::Ticks;
    use std::sync::{Arc, OnceLock};

    const SIZE: (u32, u32) = (640, 360);

    const NEW: [TextMotion; 15] = [
        TextMotion::ZoomOut,
        TextMotion::Pop,
        TextMotion::Bounce,
        TextMotion::Drop,
        TextMotion::Rise,
        TextMotion::Spin,
        TextMotion::Stretch,
        TextMotion::Blur,
        TextMotion::Flicker,
        TextMotion::Glitch,
        TextMotion::Typewriter,
        TextMotion::LetterByLetter,
        TextMotion::LetterPop,
        TextMotion::WordByWord,
        TextMotion::LineByLine,
    ];

    fn renderer() -> &'static TextRenderer {
        static R: OnceLock<TextRenderer> = OnceLock::new();
        R.get_or_init(|| TextRenderer::with_system_fonts(false))
    }

    /// Two lines, four words; enters over the first second, leaves over the
    /// last.
    fn item(kind: TextMotion) -> TextItem {
        let mut i = TextItem::new("Summer in\nItaly now", Ticks::ZERO, Ticks::from_seconds(4));
        i.style.background = Some([0, 0, 0, 120]);
        i.enter.kind = kind;
        i.enter.duration = Ticks::SECOND;
        i.exit.kind = kind;
        i.exit.duration = Ticks::SECOND;
        i
    }

    fn image(i: &TextItem) -> Arc<TextImage> {
        renderer().image(i, SIZE).unwrap()
    }

    /// Entrance progress `p` (0..=1).
    fn at(i: &TextItem, p: f64) -> TextDraw {
        let t = Ticks::from_flicks((Ticks::SECOND.flicks() as f64 * p).round() as i64);
        text_draw(i, &image(i), t, SIZE).unwrap()
    }

    /// Exit progress `p` (1 = not leaving yet, 0 = gone).
    fn leaving(i: &TextItem, p: f64) -> TextDraw {
        let left = Ticks::from_flicks((Ticks::SECOND.flicks() as f64 * p).round() as i64);
        text_draw(i, &image(i), i.end() - left, SIZE).unwrap()
    }

    fn frame(i: &TextItem, d: TextDraw) -> Frame {
        let (img, d) = renderer().resolve(&image(i), d);
        let mut f = Frame::solid(SIZE.0, SIZE.1, [20, 40, 60]);
        draw_text(&mut f, &img, &d);
        f
    }

    fn changed(f: &Frame) -> usize {
        f.rgba
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|p| p[..3] != [20, 40, 60])
            .count()
    }

    fn rest_of(i: &TextItem) -> RectF {
        image(i).rect(i, SIZE)
    }

    #[test]
    fn every_new_motion_starts_hidden_moves_and_arrives_at_rest() {
        for kind in NEW {
            let i = item(kind);
            let rest = rest_of(&i);
            // Hidden at the start.
            assert_eq!(changed(&frame(&i, at(&i, 0.0))), 0, "{kind:?} at 0");
            // In place, whole and plain at the end.
            let end = at(&i, 1.0);
            assert_eq!(end.effect, None, "{kind:?} at 1");
            assert_eq!(
                end.pieces,
                vec![TextPiece::whole(&image(&i), rest)],
                "{kind:?}"
            );
            let still = frame(&i, end);
            assert!(changed(&still) > 500, "{kind:?} visible at rest");
            if kind == TextMotion::Flicker {
                // Fully on or off at any moment (see its own test).
                continue;
            }
            // On its way half-way through.
            let half = frame(&i, at(&i, 0.45));
            assert!(half.rgba != still.rgba, "{kind:?} at 0.45");
            assert!(changed(&half) > 50, "{kind:?} partly visible at 0.45");
        }
    }

    #[test]
    fn exits_are_entrances_played_backwards() {
        for kind in NEW {
            let i = item(kind);
            for p in [0.01, 0.2, 0.5, 0.77, 0.95] {
                assert_eq!(at(&i, p), leaving(&i, p), "{kind:?} at {p}");
            }
        }
    }

    #[test]
    fn whole_block_motions_move_scale_and_turn_as_named() {
        let piece = |k: TextMotion, p: f64| {
            let d = at(&item(k), p);
            assert_eq!(d.pieces.len(), 1, "{k:?}");
            d.pieces[0]
        };
        let rest = rest_of(&item(TextMotion::Pop));
        assert!(piece(TextMotion::ZoomOut, 0.5).dst.width > rest.width);
        assert!(
            piece(TextMotion::Pop, 0.5).dst.width > rest.width,
            "overshoot"
        );
        assert!(piece(TextMotion::Pop, 0.2).dst.width < rest.width);
        assert!(piece(TextMotion::Bounce, 0.1).dst.y < rest.y, "from above");
        assert!(piece(TextMotion::Drop, 0.5).dst.y < rest.y);
        assert!(piece(TextMotion::Rise, 0.5).dst.y > rest.y);
        let spin = piece(TextMotion::Spin, 0.5);
        assert!(spin.rotation < -0.1 && spin.rotation > -TAU);
        assert!(spin.dst.width < rest.width);
        let wide = piece(TextMotion::Stretch, 0.0);
        assert!((wide.dst.width / rest.width - 1.8).abs() < 1e-9);
        assert_eq!(wide.dst.height, rest.height);
        // Scaling keeps the centre.
        for k in [
            TextMotion::ZoomOut,
            TextMotion::Pop,
            TextMotion::Spin,
            TextMotion::Stretch,
        ] {
            let p = piece(k, 0.3);
            let (pc, rc) = (p.dst.x + p.dst.width / 2.0, rest.x + rest.width / 2.0);
            assert!((pc - rc).abs() < 1e-6, "{k:?}");
        }
        assert!(matches!(
            at(&item(TextMotion::Blur), 0.5).effect,
            Some(TextEffect::Blur { radius }) if radius > 0
        ));
        assert!(matches!(
            at(&item(TextMotion::Glitch), 0.5).effect,
            Some(TextEffect::Glitch { .. })
        ));
        assert_eq!(at(&item(TextMotion::Glitch), 0.95).effect, None, "settled");
    }

    #[test]
    fn bounce_lands_and_bounces_twice() {
        let ys: Vec<f64> = (0..=1000).map(|i| bounce(f64::from(i) / 1000.0)).collect();
        assert_eq!(ys[0], 0.0);
        assert_eq!(ys[1000], 1.0);
        assert!(ys.iter().all(|y| (0.0..=1.0).contains(y)));
        // Peaks between landings: two.
        let peaks = ys
            .windows(3)
            .filter(|w| w[1] < w[0] && w[1] <= w[2] && w[1] < 0.99)
            .count();
        assert_eq!(peaks, 2, "bounce tops");
    }

    #[test]
    fn stretch_overshoots_and_settles() {
        assert!((stretch(0.0) - 1.8).abs() < 1e-9);
        assert!((stretch(1.0) - 1.0).abs() < 1e-9);
        let narrowest = (0..=100)
            .map(|i| stretch(f64::from(i) / 100.0))
            .fold(f64::MAX, f64::min);
        assert!(narrowest < 0.95, "{narrowest}");
    }

    #[test]
    fn flicker_goes_on_and_off_then_stays_on() {
        let states: Vec<bool> = (0..100).map(|i| flicker_on(i as f32 / 100.0)).collect();
        assert!(!states[0]);
        assert!(states[..80].iter().any(|s| *s) && states[..80].iter().any(|s| !*s));
        assert!(states[80..].iter().all(|s| *s));
        // The same every time.
        assert_eq!(
            states,
            (0..100)
                .map(|i| flicker_on(i as f32 / 100.0))
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn typewriter_shows_whole_letters_in_reading_order() {
        let i = item(TextMotion::Typewriter);
        let img = image(&i);
        let letters: usize = img
            .lines
            .iter()
            .map(|l| l.cells.iter().filter(|c| !c.space).count())
            .sum();
        assert_eq!(letters, 16, "Summer in / Italy now");
        let half = at(&i, 0.5);
        assert!(
            half.pieces
                .iter()
                .all(|p| p.alpha == 1.0 && p.rotation == 0.0)
        );
        // Half the letters: all of the first line ("Summerin" = 8), none of
        // the second.
        let second_top = f64::from(img.lines[1].top);
        assert!(half.pieces.iter().all(|p| p.src.y < second_top));
        // Pieces sit where they are at rest.
        let rest = rest_of(&i);
        for p in &half.pieces {
            assert!((p.dst.x - (rest.x + p.src.x)).abs() < 1e-9);
        }
        // Erasing on the way out removes the last letters first.
        let going = leaving(&i, 0.75);
        assert!(going.pieces.iter().any(|p| p.src.y >= second_top));
        let right = |d: &TextDraw| {
            d.pieces
                .iter()
                .filter(|p| p.src.y >= second_top)
                .map(|p| p.src.x + p.src.width)
                .fold(0.0, f64::max)
        };
        assert!(right(&going) < right(&leaving(&i, 0.9)));
    }

    #[test]
    fn staggered_pieces_never_overlap_in_the_image() {
        for kind in [
            TextMotion::LetterByLetter,
            TextMotion::LetterPop,
            TextMotion::WordByWord,
            TextMotion::LineByLine,
        ] {
            let d = at(&item(kind), 0.4);
            assert!(d.pieces.len() > 1, "{kind:?}");
            for (a, pa) in d.pieces.iter().enumerate() {
                for pb in &d.pieces[a + 1..] {
                    let o = intersect(pa.src, pb.src);
                    assert!(o.width * o.height < 1e-9, "{kind:?}: {pa:?} / {pb:?}");
                }
            }
        }
    }

    #[test]
    fn letters_and_words_arrive_one_after_another() {
        // Earlier letters are further along than later ones.
        let d = at(&item(TextMotion::LetterByLetter), 0.3);
        let first = d.pieces.first().unwrap();
        let last = d.pieces.last().unwrap();
        assert!(
            first.alpha > last.alpha,
            "{} vs {}",
            first.alpha,
            last.alpha
        );
        // Letter by letter rises from below.
        assert!(d.pieces.iter().any(|p| p.alpha > 0.0 && p.alpha < 1.0));
        // Word by word: the first word is in before the last one starts.
        let w = at(&item(TextMotion::WordByWord), 0.7);
        let alphas: Vec<f32> = w.pieces.iter().map(|p| p.alpha).collect();
        assert_eq!(alphas.first(), Some(&1.0));
        assert!(alphas.windows(2).all(|a| a[0] >= a[1]), "{alphas:?}");
        // Lines slide up inside their own band.
        let l = at(&item(TextMotion::LineByLine), 0.5);
        let rest = rest_of(&item(TextMotion::LineByLine));
        for p in &l.pieces {
            let c = p.clip.unwrap_or(rest);
            assert!(p.dst.y >= c.y - 1e-9, "starts below its band top");
        }
    }

    #[test]
    fn effect_images_keep_the_text_in_place() {
        let i = item(TextMotion::Blur);
        let img = image(&i);
        let blurred = apply_effect(&img, TextEffect::Blur { radius: 6 });
        assert_eq!(blurred.width, img.width + 24);
        assert_eq!(blurred.box_x, img.box_x + 12);
        let mass = |t: &TextImage| -> f64 {
            t.rgba
                .as_chunks::<4>()
                .0
                .iter()
                .map(|p| f64::from(p[3]))
                .sum()
        };
        let (a, b) = (mass(&img), mass(&blurred));
        assert!((a - b).abs() / a < 0.02, "{a} vs {b}");
        let g1 = apply_effect(&img, TextEffect::Glitch { step: 3, shift: 7 });
        let g2 = apply_effect(&img, TextEffect::Glitch { step: 3, shift: 7 });
        let g3 = apply_effect(&img, TextEffect::Glitch { step: 4, shift: 7 });
        assert_eq!(g1, g2, "deterministic");
        assert_ne!(g1.rgba, g3.rgba, "jumps with the step");
        // Pieces move onto the padded image: the box stays put.
        let d = at(&i, 0.5);
        let (out, moved) = renderer().resolve(&img, d.clone());
        assert_eq!(moved.effect, None);
        let p = moved.pieces[0];
        let k = p.dst.width / p.src.width;
        let box_x = p.dst.x + f64::from(out.box_x) * k;
        let before = d.pieces[0];
        assert!((box_x - (before.dst.x + f64::from(img.box_x) * k)).abs() < 1e-6);
        // Cached: the same image again.
        let (again, _) = renderer().resolve(&img, d);
        assert!(Arc::ptr_eq(&out, &again));
    }

    fn solid(n: u32) -> TextImage {
        TextImage {
            width: n,
            height: n,
            rgba: [255, 255, 255, 255].repeat((n * n) as usize),
            box_x: 0,
            box_y: 0,
            box_width: n,
            box_height: n,
            lines: Vec::new(),
            backdrop: None,
        }
    }

    fn lit(f: &Frame, x: u32, y: u32) -> bool {
        f.rgba[((y * f.width + x) * 4) as usize] > 128
    }

    #[test]
    fn turned_pieces_draw_turned() {
        let img = Arc::new(solid(20));
        let dst = RectF {
            x: 40.0,
            y: 20.0,
            width: 20.0,
            height: 20.0,
        };
        let piece = TextPiece {
            rotation: std::f64::consts::FRAC_PI_4,
            ..TextPiece::whole(&img, dst)
        };
        let mut f = Frame::solid(100, 60, [0, 0, 0]);
        draw_text(
            &mut f,
            &img,
            &TextDraw {
                pieces: vec![piece],
                effect: None,
                backdrop: None,
            },
        );
        assert!(lit(&f, 50, 30), "centre");
        assert!(!lit(&f, 41, 21), "corner of the unturned square");
        assert!(lit(&f, 50, 17), "tip of the diamond");
    }

    #[test]
    fn a_part_of_the_image_draws_only_that_part() {
        let mut img = solid(20);
        // Left half red.
        for y in 0..20 {
            for x in 0..10 {
                img.rgba[(y * 20 + x) * 4 + 1] = 0;
            }
        }
        let piece = TextPiece {
            src: RectF {
                x: 0.0,
                y: 0.0,
                width: 10.0,
                height: 20.0,
            },
            dst: RectF {
                x: 10.0,
                y: 10.0,
                width: 10.0,
                height: 20.0,
            },
            rotation: 0.0,
            alpha: 1.0,
            clip: None,
        };
        let img = Arc::new(img);
        let mut f = Frame::solid(60, 40, [0, 0, 255]);
        draw_text(
            &mut f,
            &img,
            &TextDraw {
                pieces: vec![piece],
                effect: None,
                backdrop: None,
            },
        );
        let px = |x: u32, y: u32| {
            let i = ((y * 60 + x) * 4) as usize;
            [f.rgba[i], f.rgba[i + 1], f.rgba[i + 2]]
        };
        assert_eq!(px(12, 20), [255, 0, 255]);
        assert_eq!(px(21, 20), [0, 0, 255], "nothing past the part");
        assert_eq!(px(9, 20), [0, 0, 255], "nothing before it");
    }

    /// Hebrew reads right to left: the letter, word and typewriter motions
    /// start at the right end (the first letter in reading order).
    #[test]
    fn right_to_left_text_reveals_from_the_right() {
        for kind in [
            TextMotion::Typewriter,
            TextMotion::LetterByLetter,
            TextMotion::LetterPop,
            TextMotion::WordByWord,
        ] {
            let mut i = item(kind);
            i.text = "שלום עולם".into();
            i.style.background = None;
            let img = image(&i);
            let line = &img.lines[0];
            let (lo, hi) = line
                .cells
                .iter()
                .filter(|c| !c.space)
                .fold((u32::MAX, 0), |(lo, hi), c| (lo.min(c.x0), hi.max(c.x1)));
            assert!(hi > lo, "{kind:?}: letters laid out");
            let d = at(&i, 0.3);
            let shown: Vec<&TextPiece> = d.pieces.iter().filter(|p| p.alpha > 0.0).collect();
            assert!(!shown.is_empty(), "{kind:?}: something shows");
            // Where the shown ink lies (weighted by how far it has come).
            let (sum, weight) = shown.iter().fold((0.0, 0.0), |(s, w), p| {
                let m = f64::from(p.alpha) * p.src.width * p.src.height;
                (s + m * (p.src.x + p.src.width / 2.0), w + m)
            });
            let centre = sum / weight;
            let mid = f64::from(lo + hi) / 2.0;
            assert!(
                centre > mid,
                "{kind:?}: shown around x {centre}, letters {lo}..{hi}"
            );
            if kind == TextMotion::Typewriter {
                let left = shown.iter().map(|p| p.src.x).fold(f64::MAX, f64::min);
                assert!(left > mid, "typewriter starts at the right: {left}");
            }
        }
    }

    /// Empty or blank text has no image; a staggered motion over an image
    /// without letters neither panics nor draws.
    #[test]
    fn staggered_motions_without_letters_draw_nothing() {
        for text in ["", "   ", "\n \n"] {
            let mut i = item(TextMotion::Typewriter);
            i.text = text.into();
            assert!(renderer().image(&i, SIZE).is_none(), "{text:?}");
        }
        let blank = TextImage {
            width: 40,
            height: 20,
            rgba: vec![0; 40 * 20 * 4],
            box_x: 0,
            box_y: 0,
            box_width: 40,
            box_height: 20,
            lines: vec![
                crate::text::TextLine {
                    top: 0,
                    bottom: 10,
                    cells: Vec::new(),
                },
                crate::text::TextLine {
                    top: 10,
                    bottom: 20,
                    cells: vec![crate::text::TextCell {
                        x0: 0,
                        x1: 40,
                        space: true,
                        source: 0,
                    }],
                },
            ],
            backdrop: None,
        };
        let img = Arc::new(blank);
        for kind in &NEW[10..] {
            let i = item(*kind);
            for p in [0.0, 0.3, 0.5, 1.0] {
                let d = at_image(&i, &img, p);
                let mut f = Frame::solid(SIZE.0, SIZE.1, [20, 40, 60]);
                let (img2, d) = renderer().resolve(&img, d);
                draw_text(&mut f, &img2, &d);
                assert_eq!(changed(&f), 0, "{kind:?} at {p}");
            }
        }
    }

    fn at_image(i: &TextItem, img: &TextImage, p: f64) -> TextDraw {
        let t = Ticks::from_flicks((Ticks::SECOND.flicks() as f64 * p).round() as i64);
        text_draw(i, img, t, SIZE).unwrap()
    }

    /// A text shorter than its entrance and exit: each takes half of it, and
    /// at the middle of that half the letters are half way in.
    #[test]
    fn short_texts_cap_their_animations_at_half() {
        for kind in [TextMotion::Typewriter, TextMotion::LineByLine] {
            let mut i = item(kind);
            i.duration = Ticks::from_millis(400);
            let img = image(&i);
            let draw = |ms| text_draw(&i, &img, Ticks::from_millis(ms), SIZE).unwrap();
            let rest = rest_of(&i);
            let at_rest = |d: &TextDraw| {
                d.pieces
                    .iter()
                    .all(|p| p.alpha == 1.0 && (p.dst.y - (rest.y + p.src.y)).abs() < 1e-6)
            };
            let mid = draw(100);
            let done = draw(200);
            assert!(!mid.pieces.is_empty(), "{kind:?}");
            // Half way through the capped entrance: not everything is in place.
            let area = |d: &TextDraw| {
                d.pieces
                    .iter()
                    .map(|p| p.src.width * p.src.height)
                    .sum::<f64>()
            };
            assert!(
                !at_rest(&mid) || area(&mid) < area(&done) - 1.0,
                "{kind:?} not all in at 100 ms"
            );
            // The entrance is done at 200 ms (half of 400), where the exit
            // starts.
            assert!(at_rest(&done), "{kind:?} in place at the half");
            assert!(frame_changes(&i, &mid) > 0, "{kind:?} draws");
        }
    }

    fn frame_changes(i: &TextItem, d: &TextDraw) -> usize {
        changed(&frame(i, d.clone()))
    }

    /// The motions from before draw exactly as they did.
    #[test]
    fn old_motions_draw_as_before() {
        for kind in &TextMotion::ALL[..11] {
            for exit in [
                TextMotion::Fade,
                TextMotion::WipeLeft,
                TextMotion::SlideDown,
                TextMotion::Zoom,
            ] {
                let mut i = item(*kind);
                i.enter.duration = Ticks::from_millis(700);
                i.exit.kind = exit;
                let img = image(&i);
                for ms in (0..4_000).step_by(37) {
                    let t = Ticks::from_millis(ms);
                    let new = text_draw(&i, &img, t, SIZE).unwrap();
                    let old = legacy_text_draw(&i, &img, t, SIZE).unwrap();
                    assert_eq!(new.effect, None);
                    assert_eq!(
                        new.pieces,
                        vec![TextPiece {
                            dst: old.dst,
                            alpha: old.alpha,
                            clip: old.clip,
                            ..TextPiece::whole(&img, old.dst)
                        }],
                        "{kind:?} / {exit:?} at {ms} ms"
                    );
                }
            }
        }
    }

    struct Legacy {
        dst: RectF,
        alpha: f32,
        clip: Option<RectF>,
    }

    /// `text_draw` as it was before the new motions (copied unchanged).
    fn legacy_text_draw(
        item: &TextItem,
        img: &TextImage,
        t: clipforge_core::Ticks,
        (w, h): (u32, u32),
    ) -> Option<Legacy> {
        if !item.visible_at(t) {
            return None;
        }
        let phase = item.phase_at(t);
        let rest = img.rect(item, (w, h));
        let bx = box_rect(item, img, (w, h));
        let mut draw = Legacy {
            dst: rest,
            alpha: 1.0,
            clip: None,
        };
        // Slides travel 8 % of the short side.
        let dist = f64::from(w.min(h)) * 0.08;
        for (kind, p, entering) in [
            (phase.enter.0, phase.enter.1, true),
            (phase.exit.0, phase.exit.1, false),
        ] {
            if p >= 1.0 {
                continue;
            }
            let e = ease(p);
            let away = f64::from(1.0 - e) * dist;
            // Entering moves *towards* the named direction and arrives; exiting
            // continues in the named direction and leaves.
            let sign = if entering { 1.0 } else { -1.0 };
            match kind {
                TextMotion::Cut => {}
                TextMotion::Fade => draw.alpha *= e,
                TextMotion::SlideLeft => {
                    draw.dst.x += sign * away;
                    draw.alpha *= e;
                }
                TextMotion::SlideRight => {
                    draw.dst.x -= sign * away;
                    draw.alpha *= e;
                }
                TextMotion::SlideUp => {
                    draw.dst.y += sign * away;
                    draw.alpha *= e;
                }
                TextMotion::SlideDown => {
                    draw.dst.y -= sign * away;
                    draw.alpha *= e;
                }
                TextMotion::WipeLeft
                | TextMotion::WipeRight
                | TextMotion::WipeUp
                | TextMotion::WipeDown => {
                    // The visible part of the block grows (entering) or shrinks
                    // (exiting) with the edge moving in the named direction.
                    let full = rest;
                    let f = f64::from(e);
                    let c = match (kind, entering) {
                        (TextMotion::WipeLeft, true) | (TextMotion::WipeRight, false) => RectF {
                            x: full.x + full.width * (1.0 - f),
                            width: full.width * f,
                            ..full
                        },
                        (TextMotion::WipeRight, true) | (TextMotion::WipeLeft, false) => RectF {
                            width: full.width * f,
                            ..full
                        },
                        (TextMotion::WipeUp, true) | (TextMotion::WipeDown, false) => RectF {
                            y: full.y + full.height * (1.0 - f),
                            height: full.height * f,
                            ..full
                        },
                        _ => RectF {
                            height: full.height * f,
                            ..full
                        },
                    };
                    draw.clip = Some(match draw.clip {
                        Some(prev) => intersect(prev, c),
                        None => c,
                    });
                }
                TextMotion::Zoom => {
                    let s = 0.7 + 0.3 * f64::from(e);
                    let (cx, cy) = (bx.x + bx.width / 2.0, bx.y + bx.height / 2.0);
                    draw.dst = RectF {
                        x: cx + (draw.dst.x - cx) * s,
                        y: cy + (draw.dst.y - cy) * s,
                        width: draw.dst.width * s,
                        height: draw.dst.height * s,
                    };
                    draw.alpha *= e;
                }
                _ => {}
            }
        }
        Some(draw)
    }
}
