//! Text items: layout with `parley`, glyphs with `swash`. Fonts are the
//! bundled ones (SIL Open Font License, the same everywhere) and the ones
//! installed on the machine; a missing family falls back to the default.
//!
//! A text becomes a straight-alpha RGBA image of its block (glyphs plus
//! shadow or background box) with the text box's position inside it. The
//! image depends on the text, style and box width, not on the position, so
//! moving a text reuses the cached image. Both compositors draw it over the
//! finished frame with the item's entrance / exit movement.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

use clipforge_core::text::{DEFAULT_FONT, FRAME_UNITS, TextAlign, TextItem, TextStyle};
use parley::fontique::{Blob, Collection, CollectionOptions, SourceCache};
use parley::{
    Alignment, AlignmentOptions, FontContext, FontFamily, FontStyle, FontWeight, Layout,
    LayoutContext, LineHeight, PositionedLayoutItem, StyleProperty,
};
use swash::FontRef;
use swash::scale::{Render, ScaleContext, Source};
use swash::zeno::{Angle, Format, Transform, Vector};

use crate::draw::RectF;
pub use crate::text_motion::{TextDraw, TextPiece, draw_text, text_draw};
use crate::text_motion::{TextEffect, apply_effect};

/// The bundled fonts.
static FONTS: [&[u8]; 6] = [
    include_bytes!("../../../assets/fonts/InterVariable.ttf"),
    include_bytes!("../../../assets/fonts/Montserrat.ttf"),
    include_bytes!("../../../assets/fonts/PlayfairDisplay.ttf"),
    include_bytes!("../../../assets/fonts/BebasNeue.ttf"),
    include_bytes!("../../../assets/fonts/DancingScript.ttf"),
    include_bytes!("../../../assets/fonts/Caveat.ttf"),
];

/// Rendered text blocks kept per renderer.
const CACHE_ENTRIES: usize = 48;

/// A rendered text block.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextImage {
    pub width: u32,
    pub height: u32,
    /// Straight-alpha RGBA.
    pub rgba: Vec<u8>,
    /// Top-left of the text box inside the image (the rest is room for the
    /// shadow or the background box).
    pub box_x: u32,
    pub box_y: u32,
    /// Size of the text box: the item's width × the laid-out height.
    pub box_width: u32,
    pub box_height: u32,
    /// The laid-out lines, top to bottom, for motions that move letters,
    /// words or lines.
    pub lines: Vec<TextLine>,
    /// The background box, when the style has one.
    pub backdrop: Option<TextBackdrop>,
}

/// The background box of a text image and the image without it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextBackdrop {
    /// The box, image pixels (`x1`, `y1` exclusive).
    pub x0: u32,
    pub y0: u32,
    pub x1: u32,
    pub y1: u32,
    /// Straight-alpha RGBA.
    pub colour: [u8; 4],
    /// The glyphs alone, same size as the whole image.
    pub glyphs: Arc<TextImage>,
}

/// One laid-out line of a text image (image pixels).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextLine {
    pub top: u32,
    pub bottom: u32,
    /// Letters (grapheme clusters) left to right (`TextCell::source`
    /// gives the reading order).
    pub cells: Vec<TextCell>,
}

/// One letter or space of a line: its advance, image pixels.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct TextCell {
    pub x0: u32,
    pub x1: u32,
    /// White space (or a line break): belongs to the letter before it.
    pub space: bool,
    /// Byte offset of the letter in the text: the reading order, which
    /// differs from the left-to-right cell order in right-to-left text.
    pub source: u32,
}

impl TextImage {
    /// Where the image goes in a `w × h` frame for `item` (no movement).
    #[must_use]
    pub fn rect(&self, item: &TextItem, (w, h): (u32, u32)) -> RectF {
        let b = box_rect(item, self, (w, h));
        RectF {
            x: b.x - f64::from(self.box_x),
            y: b.y - f64::from(self.box_y),
            width: f64::from(self.width),
            height: f64::from(self.height),
        }
    }
}

/// The text box of `item` in frame pixels.
#[must_use]
pub fn box_rect(item: &TextItem, img: &TextImage, (w, h): (u32, u32)) -> RectF {
    let cx = f64::from(item.x) / f64::from(FRAME_UNITS) * f64::from(w);
    let cy = f64::from(item.y) / f64::from(FRAME_UNITS) * f64::from(h);
    RectF {
        x: (cx - f64::from(img.box_width) / 2.0).round(),
        y: (cy - f64::from(img.box_height) / 2.0).round(),
        width: f64::from(img.box_width),
        height: f64::from(img.box_height),
    }
}

#[derive(Clone, PartialEq, Eq, Hash)]
struct Key {
    text: String,
    style: TextStyle,
    box_width: u32,
    short_side: u32,
}

struct Engine {
    fonts: FontContext,
    layouts: LayoutContext<[u8; 4]>,
    scaler: ScaleContext,
}

struct Cache {
    images: HashMap<Key, Arc<TextImage>>,
    order: Vec<Key>,
    /// Images with an effect applied, most recently used last; the source
    /// image is kept so its pointer stays unique.
    effects: Vec<(Arc<TextImage>, TextEffect, Arc<TextImage>)>,
}

/// Effect images kept per renderer (one animation needs a few dozen over
/// its duration, each once).
const EFFECT_ENTRIES: usize = 8;

/// Lays out and rasterises text items. Owned by each compositor (and by
/// the editor, for hit boxes).
pub struct TextRenderer {
    system_fonts: bool,
    /// Created on first use: reading the installed fonts takes a moment,
    /// and frames without text never need it.
    engine: OnceLock<(Mutex<Engine>, Vec<String>)>,
    cache: Mutex<Cache>,
}

impl std::fmt::Debug for TextRenderer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TextRenderer").finish_non_exhaustive()
    }
}

impl Default for TextRenderer {
    fn default() -> Self {
        Self::new()
    }
}

impl TextRenderer {
    #[must_use]
    pub fn new() -> TextRenderer {
        Self::with_system_fonts(true)
    }

    /// `system_fonts: false` limits the renderer to the bundled fonts (for
    /// tests that must not depend on the machine).
    #[must_use]
    pub fn with_system_fonts(system_fonts: bool) -> TextRenderer {
        TextRenderer {
            system_fonts,
            engine: OnceLock::new(),
            cache: Mutex::new(Cache {
                images: HashMap::new(),
                order: Vec::new(),
                effects: Vec::new(),
            }),
        }
    }

    fn engine(&self) -> &(Mutex<Engine>, Vec<String>) {
        self.engine.get_or_init(|| {
            let (collection, families) = if self.system_fonts {
                let (c, f) = catalogue();
                (c.clone(), f.clone())
            } else {
                build_collection(false)
            };
            let engine = Engine {
                fonts: FontContext {
                    collection,
                    source_cache: SourceCache::default(),
                },
                layouts: LayoutContext::new(),
                scaler: ScaleContext::new(),
            };
            (Mutex::new(engine), families)
        })
    }

    /// Every font family available, sorted case-insensitively.
    #[must_use]
    pub fn families(&self) -> &[String] {
        &self.engine().1
    }

    /// Whether `family` can be drawn as itself (not the fallback).
    #[must_use]
    pub fn has_family(&self, family: &str) -> bool {
        self.families().iter().any(|f| f == family)
    }

    /// The rendered block of `item` for a `w × h` frame; `None` for empty
    /// text.
    #[must_use]
    pub fn image(&self, item: &TextItem, (w, h): (u32, u32)) -> Option<Arc<TextImage>> {
        if item.text.trim().is_empty() || w == 0 || h == 0 {
            return None;
        }
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let box_width = (f64::from(item.width.max(1)) / f64::from(FRAME_UNITS) * f64::from(w))
            .round()
            .max(1.0) as u32;
        let key = Key {
            text: item.text.clone(),
            style: item.style.clone(),
            box_width,
            short_side: w.min(h),
        };
        if let Some(hit) = self
            .cache
            .lock()
            .ok()
            .and_then(|c| c.images.get(&key).cloned())
        {
            return Some(hit);
        }
        let image = {
            let mut engine = self.engine().0.lock().ok()?;
            Arc::new(render_block(
                &mut engine,
                &item.text,
                &item.style,
                box_width,
                w.min(h),
            )?)
        };
        if let Ok(mut cache) = self.cache.lock() {
            if cache.images.len() >= CACHE_ENTRIES && !cache.order.is_empty() {
                let oldest = cache.order.remove(0);
                cache.images.remove(&oldest);
            }
            cache.order.push(key.clone());
            cache.images.insert(key, Arc::clone(&image));
        }
        Some(image)
    }

    /// The image and draw for `d` (made for `img`) without an effect left:
    /// with an effect, the effect's image (cached) and the pieces moved
    /// onto it. Both compositors draw what this returns.
    #[must_use]
    pub fn resolve(&self, img: &Arc<TextImage>, d: TextDraw) -> (Arc<TextImage>, TextDraw) {
        let Some(effect) = d.effect else {
            return (Arc::clone(img), d);
        };
        let cached = self.cache.lock().ok().and_then(|mut c| {
            let pos = c
                .effects
                .iter()
                .position(|(src, e, _)| Arc::ptr_eq(src, img) && *e == effect)?;
            let entry = c.effects.remove(pos);
            let out = Arc::clone(&entry.2);
            c.effects.push(entry);
            Some(out)
        });
        let out = cached.unwrap_or_else(|| {
            let out = Arc::new(apply_effect(img, effect));
            if let Ok(mut c) = self.cache.lock() {
                if c.effects.len() >= EFFECT_ENTRIES {
                    c.effects.remove(0);
                }
                c.effects.push((Arc::clone(img), effect, Arc::clone(&out)));
            }
            out
        });
        let pieces = crate::text_motion::pieces_for_effect(img, &out, &d.pieces);
        (
            out,
            TextDraw {
                pieces,
                effect: None,
                backdrop: None,
            },
        )
    }

    /// The text box of `item` in a `w × h` frame (pixels), for hit testing
    /// and selection handles. Empty text gets a box one line high.
    #[must_use]
    pub fn hit_box(&self, item: &TextItem, (w, h): (u32, u32)) -> RectF {
        if let Some(img) = self.image(item, (w, h)) {
            return box_rect(item, &img, (w, h));
        }
        let line = f64::from(item.style.points) / f64::from(TextStyle::REFERENCE_LINES)
            * f64::from(w.min(h))
            * 1.25;
        let bw = f64::from(item.width) / f64::from(FRAME_UNITS) * f64::from(w);
        let cx = f64::from(item.x) / f64::from(FRAME_UNITS) * f64::from(w);
        let cy = f64::from(item.y) / f64::from(FRAME_UNITS) * f64::from(h);
        RectF {
            x: cx - bw / 2.0,
            y: cy - line / 2.0,
            width: bw,
            height: line,
        }
    }
}

/// Installed and bundled fonts, read once per process: listing the system
/// fonts takes a noticeable moment, so renderers share one catalogue.
fn catalogue() -> &'static (Collection, Vec<String>) {
    static CATALOGUE: OnceLock<(Collection, Vec<String>)> = OnceLock::new();
    CATALOGUE.get_or_init(|| build_collection(true))
}

/// Reads the font catalogue now (call from a background thread at start-up
/// so the first text does not wait for it).
pub fn preload_fonts() {
    let _ = catalogue();
}

fn build_collection(system_fonts: bool) -> (Collection, Vec<String>) {
    let mut collection = Collection::new(CollectionOptions {
        shared: false,
        system_fonts,
    });
    for data in FONTS {
        collection.register_fonts(Blob::new(Arc::new(data)), None);
    }
    let mut families: Vec<String> = collection
        .family_names()
        .filter(|n| !n.starts_with('.'))
        .map(str::to_owned)
        .collect();
    families.sort_by_key(|n| n.to_lowercase());
    families.dedup();
    (collection, families)
}

#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_possible_wrap,
    clippy::cast_precision_loss
)]
fn render_block(
    engine: &mut Engine,
    text: &str,
    style: &TextStyle,
    box_width: u32,
    short_side: u32,
) -> Option<TextImage> {
    let size = (f32::from(style.points) / f32::from(TextStyle::REFERENCE_LINES)
        * short_side as f32)
        .max(1.0);
    let text = text.trim_end();
    // The chosen family, then the default font for anything it lacks (or
    // when it is not installed on this machine).
    let family = format!("\"{}\", \"{DEFAULT_FONT}\"", style.font.replace('"', ""));
    let mut builder = engine
        .layouts
        .ranged_builder(&mut engine.fonts, text, 1.0, true);
    builder.push_default(StyleProperty::FontFamily(FontFamily::Source(family.into())));
    builder.push_default(StyleProperty::FontSize(size));
    builder.push_default(StyleProperty::FontWeight(FontWeight::new(if style.bold {
        700.0
    } else {
        400.0
    })));
    if style.italic {
        builder.push_default(StyleProperty::FontStyle(FontStyle::Italic));
    }
    builder.push_default(StyleProperty::LineHeight(LineHeight::FontSizeRelative(
        1.25,
    )));
    let mut layout: Layout<[u8; 4]> = builder.build(text);
    layout.break_all_lines(Some(box_width as f32));
    let align = match style.align {
        TextAlign::Left => Alignment::Left,
        TextAlign::Center => Alignment::Center,
        TextAlign::Right => Alignment::Right,
    };
    layout.align(align, AlignmentOptions::default());

    let box_height = layout.height().ceil().max(1.0) as u32;
    let u = short_side as f32 / 1080.0;
    let blur = (6.0 * u).round().max(1.0) as u32;
    let shadow_dy = (3.0 * u).round() as u32;
    // Background padding around the lines, and room for the shadow.
    let pad_bg = if style.background.is_some() {
        (size * 0.3).round() as u32
    } else {
        0
    };
    let margin = pad_bg.max(if style.shadow {
        blur * 2 + shadow_dy
    } else {
        1
    });
    let (cw, ch) = (box_width + 2 * margin, box_height + 2 * margin);
    let (ox, oy) = (margin as f32, margin as f32);

    let (mut mask, extent) = rasterise(engine, &layout, cw, ch, ox, oy, style.italic);
    if style.underline {
        underline(&layout, &mut mask, cw, ch, ox, oy);
    }
    let [r, g, b, a] = style.color;
    let mut rgba = vec![0u8; (cw * ch * 4) as usize];
    // Transparent pixels carry the text colour so bilinear sampling (moves,
    // zooms) never pulls in a dark fringe.
    for px in rgba.as_chunks_mut::<4>().0 {
        *px = [r, g, b, 0];
    }
    let mut backdrop = None;
    if let Some(bg) = style.background {
        // A box around the lines actually drawn, not the whole text box.
        let (x0, x1) = extent;
        let bx0 = (ox + x0 - pad_bg as f32).floor().max(0.0) as u32;
        let bx1 = ((ox + x1 + pad_bg as f32).ceil() as u32).min(cw);
        let by0 = margin - pad_bg;
        let by1 = (margin + box_height + pad_bg).min(ch);
        backdrop = Some((bx0, by0, bx1, by1, bg));
        for y in by0..by1 {
            for x in bx0..bx1 {
                let i = ((y * cw + x) * 4) as usize;
                rgba[i..i + 4].copy_from_slice(&bg);
            }
        }
    } else if style.shadow {
        let blurred = box_blur(&mask, cw, ch, blur);
        for y in 0..ch {
            for x in 0..cw {
                let sy = y.checked_sub(shadow_dy);
                let sa = sy.map_or(0, |sy| blurred[(sy * cw + x) as usize]);
                let i = ((y * cw + x) * 4) as usize;
                rgba[i..i + 4].copy_from_slice(&[0, 0, 0, (u32::from(sa) * 180 / 255) as u8]);
            }
        }
    }
    // Glyphs over the shadow / box (straight-alpha "over").
    let text_alpha = f32::from(a) / 255.0;
    for (i, &m) in mask.iter().enumerate() {
        if m == 0 {
            continue;
        }
        let px = &mut rgba[i * 4..i * 4 + 4];
        let sa = f32::from(m) / 255.0 * text_alpha;
        let da = f32::from(px[3]) / 255.0;
        let out_a = sa + da * (1.0 - sa);
        for (c, s) in [r, g, b].into_iter().enumerate() {
            let s = f32::from(s);
            let d = f32::from(px[c]);
            px[c] = ((s * sa + d * da * (1.0 - sa)) / out_a).round() as u8;
        }
        px[3] = (out_a * 255.0).round() as u8;
    }
    let lines = line_cells(&layout, cw, ch, ox, oy);
    // With a box, the glyphs alone too: letter / word / line motions move
    // the glyphs over a box that stays.
    let backdrop = backdrop.map(|(x0, y0, x1, y1, colour)| {
        let mut glyphs = vec![0u8; rgba.len()];
        for (px, &m) in glyphs.as_chunks_mut::<4>().0.iter_mut().zip(&mask) {
            let alpha = (f32::from(m) / 255.0 * text_alpha * 255.0).round() as u8;
            *px = [r, g, b, alpha];
        }
        TextBackdrop {
            x0,
            y0,
            x1,
            y1,
            colour,
            glyphs: Arc::new(TextImage {
                width: cw,
                height: ch,
                rgba: glyphs,
                box_x: margin,
                box_y: margin,
                box_width,
                box_height,
                lines: lines.clone(),
                backdrop: None,
            }),
        }
    });
    Some(TextImage {
        width: cw,
        height: ch,
        rgba,
        box_x: margin,
        box_y: margin,
        box_width,
        box_height,
        lines,
        backdrop,
    })
}

/// The lines and letters of the layout on a `cw × ch` canvas, the layout
/// origin at (`ox`, `oy`).
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss
)]
fn line_cells(layout: &Layout<[u8; 4]>, cw: u32, ch: u32, ox: f32, oy: f32) -> Vec<TextLine> {
    let px = |v: f32, max: u32| (v.round().max(0.0) as u32).min(max);
    layout
        .lines()
        .map(|line| {
            let m = line.metrics();
            let mut cells = Vec::new();
            for item in line.items() {
                let PositionedLayoutItem::GlyphRun(glyph_run) = item else {
                    continue;
                };
                let mut x = ox + glyph_run.offset();
                let run = glyph_run.run();
                for cluster in run.visual_clusters() {
                    let x1 = x + cluster.advance();
                    if !cluster.is_ligature_continuation() {
                        cells.push(TextCell {
                            x0: px(x, cw),
                            x1: px(x1, cw),
                            space: cluster.is_space_or_nbsp()
                                || cluster.is_hard_line_break()
                                || cluster.source_char().is_whitespace(),
                            source: u32::try_from(cluster.text_range().start).unwrap_or(u32::MAX),
                        });
                    } else if let Some(last) = cells.last_mut() {
                        last.x1 = px(x1, cw);
                        let start = u32::try_from(cluster.text_range().start).unwrap_or(u32::MAX);
                        last.source = last.source.min(start);
                    }
                    x = x1;
                }
            }
            TextLine {
                top: px(oy + m.block_min_coord, ch),
                bottom: px(oy + m.block_max_coord, ch),
                cells,
            }
        })
        .collect()
}

/// Coverage mask (0–255) of the layout on a `cw × ch` canvas, and the
/// horizontal extent of the lines (relative to the layout origin).
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_possible_wrap,
    clippy::too_many_arguments
)]
fn rasterise(
    engine: &mut Engine,
    layout: &Layout<[u8; 4]>,
    cw: u32,
    ch: u32,
    origin_x: f32,
    origin_y: f32,
    want_italic: bool,
) -> (Vec<u8>, (f32, f32)) {
    let mut mask = vec![0u8; (cw * ch) as usize];
    let (mut min_x, mut max_x) = (f32::MAX, f32::MIN);
    for line in layout.lines() {
        let m = line.metrics();
        min_x = min_x.min(m.offset);
        max_x = max_x.max(m.offset + m.advance - m.trailing_whitespace);
        for item in line.items() {
            let PositionedLayoutItem::GlyphRun(glyph_run) = item else {
                continue;
            };
            let run = glyph_run.run();
            let font = run.font();
            let Some(font_ref) = FontRef::from_index(font.data.as_ref(), font.index as usize)
            else {
                continue;
            };
            let synthesis = run.synthesis();
            let mut scaler = engine
                .scaler
                .builder(font_ref)
                .size(run.font_size())
                .hint(false)
                .normalized_coords(run.normalized_coords())
                .build();
            // Fonts without an italic get a slant; without a bold, a thicker
            // outline.
            let skew = synthesis
                .skew()
                .or(want_italic.then_some(14.0))
                .filter(|a| *a != 0.0);
            let transform =
                skew.map(|deg| Transform::skew(Angle::from_degrees(deg), Angle::from_degrees(0.0)));
            for glyph in glyph_run.positioned_glyphs() {
                let gx = origin_x + glyph.x;
                let gy = origin_y + glyph.y;
                let mut render = Render::new(&[Source::Outline]);
                render
                    .format(Format::Alpha)
                    .transform(transform)
                    .offset(Vector::new(gx.fract(), gy.fract()));
                if synthesis.embolden() {
                    render.embolden(run.font_size() / 30.0);
                }
                let Some(image) = render.render(&mut scaler, glyph.id as u16) else {
                    continue;
                };
                let p = image.placement;
                let left = gx.floor() as i32 + p.left;
                let top = gy.floor() as i32 - p.top;
                for row in 0..p.height as i32 {
                    let y = top + row;
                    if y < 0 || y >= ch as i32 {
                        continue;
                    }
                    for col in 0..p.width as i32 {
                        let x = left + col;
                        if x < 0 || x >= cw as i32 {
                            continue;
                        }
                        let a = image.data[(row * p.width as i32 + col) as usize];
                        let m = &mut mask[(y as u32 * cw + x as u32) as usize];
                        *m = (*m).max(a);
                    }
                }
            }
        }
    }
    if min_x > max_x {
        (min_x, max_x) = (0.0, 0.0);
    }
    (mask, (min_x, max_x))
}

/// Draws an underline under every glyph run, at the font's own underline
/// position and thickness.
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_possible_wrap
)]
fn underline(layout: &Layout<[u8; 4]>, mask: &mut [u8], cw: u32, ch: u32, ox: f32, oy: f32) {
    for line in layout.lines() {
        for item in line.items() {
            let PositionedLayoutItem::GlyphRun(glyph_run) = item else {
                continue;
            };
            let m = glyph_run.run().metrics();
            let thickness = m.underline_size.max(1.0);
            // Offsets are positive upwards (font convention).
            let top = oy + glyph_run.baseline() - m.underline_offset - thickness / 2.0;
            let (x0, x1) = (
                ox + glyph_run.offset(),
                ox + glyph_run.offset() + glyph_run.advance(),
            );
            let y0 = top.floor().max(0.0) as u32;
            let y1 = ((top + thickness).ceil() as u32).min(ch);
            for y in y0..y1 {
                // Partial coverage on the top and bottom rows.
                let cover =
                    ((top + thickness).min(y as f32 + 1.0) - top.max(y as f32)).clamp(0.0, 1.0);
                let a = (cover * 255.0).round() as u8;
                for x in (x0.floor().max(0.0) as u32)..(x1.ceil() as u32).min(cw) {
                    let px = &mut mask[(y * cw + x) as usize];
                    *px = (*px).max(a);
                }
            }
        }
    }
}

/// Two passes of a separable box blur (close to a Gaussian).
fn box_blur(mask: &[u8], w: u32, h: u32, radius: u32) -> Vec<u8> {
    let (w, h, r) = (w as usize, h as usize, radius as usize);
    let mut a: Vec<u16> = mask.iter().map(|v| u16::from(*v)).collect();
    let mut b = vec![0u16; a.len()];
    let span = (2 * r + 1) as u32;
    for _ in 0..2 {
        for y in 0..h {
            for x in 0..w {
                let lo = x.saturating_sub(r);
                let hi = (x + r).min(w - 1);
                let sum: u32 = a[y * w + lo..=y * w + hi]
                    .iter()
                    .map(|v| u32::from(*v))
                    .sum();
                #[allow(clippy::cast_possible_truncation)]
                {
                    b[y * w + x] = (sum / span) as u16;
                }
            }
        }
        for y in 0..h {
            for x in 0..w {
                let lo = y.saturating_sub(r);
                let hi = (y + r).min(h - 1);
                let sum: u32 = (lo..=hi).map(|yy| u32::from(b[yy * w + x])).sum();
                #[allow(clippy::cast_possible_truncation)]
                {
                    a[y * w + x] = (sum / span) as u16;
                }
            }
        }
    }
    #[allow(clippy::cast_possible_truncation)]
    a.into_iter().map(|v| v.min(255) as u8).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::frame::Frame;
    use clipforge_core::Ticks;
    use clipforge_core::text::TextMotion;

    fn item(text: &str) -> TextItem {
        TextItem::new(text, Ticks::ZERO, Ticks::from_seconds(4))
    }

    fn coverage(img: &TextImage) -> usize {
        img.rgba
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|p| p[3] > 128)
            .count()
    }

    #[test]
    fn empty_text_renders_nothing_but_has_a_hit_box() {
        let t = TextRenderer::with_system_fonts(false);
        assert!(t.image(&item("  \n"), (1920, 1080)).is_none());
        let b = t.hit_box(&item(""), (1920, 1080));
        assert!((b.x + b.width / 2.0 - 960.0).abs() < 1.0 && b.height > 10.0);
    }

    #[test]
    fn every_bundled_font_draws_glyphs() {
        let t = TextRenderer::with_system_fonts(false);
        let mut sizes = Vec::new();
        for font in clipforge_core::BUNDLED_FONTS {
            assert!(t.has_family(font), "{font} registered");
            let mut i = item("Summer 2026");
            i.style.font = font.to_owned();
            i.style.shadow = false;
            let img = t.image(&i, (1920, 1080)).unwrap();
            assert!(coverage(&img) > 300, "{font} drew glyphs");
            sizes.push(coverage(&img));
        }
        sizes.dedup();
        assert!(sizes.len() > 3, "fonts look different: {sizes:?}");
    }

    #[test]
    fn a_missing_family_falls_back_to_the_default_font() {
        let t = TextRenderer::with_system_fonts(false);
        let mut i = item("Fallback");
        i.style.shadow = false;
        let default = t.image(&i, (1280, 720)).unwrap();
        i.style.font = "No Such Font".into();
        let missing = t.image(&i, (1280, 720)).unwrap();
        assert_eq!(missing.rgba, default.rgba);
        assert!(!t.has_family("No Such Font"));
    }

    #[test]
    fn system_fonts_are_listed_with_the_bundled_ones() {
        let t = TextRenderer::new();
        let families = t.families();
        for font in clipforge_core::BUNDLED_FONTS {
            assert!(families.iter().any(|f| f == font), "{font}");
        }
        let lower: Vec<String> = families.iter().map(|f| f.to_lowercase()).collect();
        let mut sorted = lower.clone();
        sorted.sort();
        assert_eq!(lower, sorted);
    }

    #[test]
    fn underline_draws_a_line_under_the_text() {
        let t = TextRenderer::with_system_fonts(false);
        let mut i = item("underline");
        i.style.shadow = false;
        let plain = t.image(&i, (1280, 720)).unwrap();
        i.style.underline = true;
        let under = t.image(&i, (1280, 720)).unwrap();
        assert!(coverage(&under) > coverage(&plain));
        // A long unbroken run of opaque pixels below the middle: the line.
        let longest_run = |img: &TextImage, y: u32| {
            let w = img.width as usize;
            let row = &img.rgba[(y as usize * w) * 4..(y as usize * w + w) * 4];
            let (mut best, mut run) = (0usize, 0usize);
            for p in row.as_chunks::<4>().0 {
                run = if p[3] > 200 { run + 1 } else { 0 };
                best = best.max(run);
            }
            best
        };
        let lower_half = under.height / 2..under.height;
        let under_best = lower_half
            .clone()
            .map(|y| longest_run(&under, y))
            .max()
            .unwrap_or(0);
        let plain_best = lower_half
            .map(|y| longest_run(&plain, y))
            .max()
            .unwrap_or(0);
        assert!(
            under_best > 150 && plain_best < 60,
            "{under_best} vs {plain_best}"
        );
    }

    #[test]
    fn position_and_width_come_from_the_item() {
        let t = TextRenderer::new();
        let mut i = item("Rome");
        i.x = 2_500;
        i.y = 8_000;
        i.width = 4_000;
        let img = t.image(&i, (1920, 1080)).unwrap();
        assert_eq!(img.box_width, 768);
        let b = box_rect(&i, &img, (1920, 1080));
        assert!((b.x + b.width / 2.0 - 480.0).abs() <= 1.0);
        assert!((b.y + b.height / 2.0 - 864.0).abs() <= 1.0);
        // Moving reuses the cached image.
        i.x = 7_000;
        assert!(Arc::ptr_eq(&img, &t.image(&i, (1920, 1080)).unwrap()));
        // Long text wraps inside the box: taller box.
        i.text = "A caption long enough to wrap onto several lines in a narrow box".into();
        let tall = t.image(&i, (1920, 1080)).unwrap();
        assert!(tall.box_height > img.box_height * 2);
    }

    #[test]
    fn size_scales_with_the_short_side() {
        let t = TextRenderer::new();
        let i = item("Hello");
        let big = t.image(&i, (1920, 1080)).unwrap();
        let small = t.image(&i, (960, 540)).unwrap();
        let ratio = f64::from(big.box_height) / f64::from(small.box_height);
        assert!((ratio - 2.0).abs() < 0.15, "{ratio}");
        let mut larger = i;
        larger.style.points = 128;
        assert!(t.image(&larger, (1920, 1080)).unwrap().box_height > big.box_height * 3 / 2);
    }

    #[test]
    fn bold_italic_colour_and_background_change_the_pixels() {
        let t = TextRenderer::new();
        let mut i = item("Style");
        i.style.shadow = false;
        let plain = t.image(&i, (1280, 720)).unwrap();
        let mut bold = i.clone();
        bold.style.bold = true;
        assert!(coverage(&t.image(&bold, (1280, 720)).unwrap()) > coverage(&plain));
        let mut italic = i.clone();
        italic.style.italic = true;
        assert_ne!(t.image(&italic, (1280, 720)).unwrap().rgba, plain.rgba);
        let mut red = i.clone();
        red.style.color = [255, 0, 0, 255];
        let img = t.image(&red, (1280, 720)).unwrap();
        assert!(
            img.rgba
                .as_chunks::<4>()
                .0
                .iter()
                .any(|p| p[3] == 255 && p[0] == 255 && p[1] == 0)
        );
        let mut boxed = i;
        boxed.style.background = Some([0, 0, 0, 200]);
        let img = t.image(&boxed, (1280, 720)).unwrap();
        let tinted = img
            .rgba
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|p| p[3] >= 200)
            .count();
        assert!(tinted > coverage(&plain) * 2, "box behind the text");
    }

    #[test]
    fn entrances_and_exits_move_fade_and_reveal() {
        let t = TextRenderer::new();
        let mut i = item("Hi");
        let img = t.image(&i, (1920, 1080)).unwrap();
        let rest = img.rect(&i, (1920, 1080));
        let at = |i: &TextItem, ms: i64| {
            let d = text_draw(i, &img, Ticks::from_millis(ms), (1920, 1080)).unwrap();
            assert_eq!(d.pieces.len(), 1);
            assert!(d.effect.is_none());
            d.pieces[0]
        };
        assert!(text_draw(&i, &img, Ticks::from_seconds(4), (1920, 1080)).is_none());
        // Fade in / out.
        assert!(at(&i, 0).alpha < 0.01);
        assert!((at(&i, 2_000).alpha - 1.0).abs() < 1e-6);
        assert!(at(&i, 3_999).alpha < 0.01);
        // Slide left: arrives from the right, leaves to the left.
        i.enter.kind = TextMotion::SlideLeft;
        i.exit.kind = TextMotion::SlideLeft;
        assert!(at(&i, 100).dst.x > rest.x);
        assert!((at(&i, 2_000).dst.x - rest.x).abs() < 1e-9);
        assert!(at(&i, 3_900).dst.x < rest.x);
        // Wipe right: the visible part grows from the left edge.
        i.enter.kind = TextMotion::WipeRight;
        let c = at(&i, 250).clip.unwrap();
        assert!((c.x - rest.x).abs() < 1e-9 && c.width < rest.width && c.width > 0.0);
        // Zoom: smaller at the start, centred on the box.
        i.enter.kind = TextMotion::Zoom;
        let z = at(&i, 100);
        assert!(z.dst.width < rest.width);
        let (zc, rc) = (z.dst.x + z.dst.width / 2.0, rest.x + rest.width / 2.0);
        assert!((zc - rc).abs() < 1.0);
    }

    #[test]
    fn drawing_blends_over_the_frame_and_respects_the_clip() {
        let img = TextImage {
            width: 20,
            height: 20,
            rgba: [255, 255, 255, 255].repeat(400),
            box_x: 0,
            box_y: 0,
            box_width: 20,
            box_height: 20,
            lines: Vec::new(),
            backdrop: None,
        };
        let px = |f: &Frame, x: usize, y: usize| {
            let i = (y * 100 + x) * 4;
            [f.rgba[i], f.rgba[i + 1], f.rgba[i + 2]]
        };
        let d = TextPiece {
            clip: Some(RectF {
                x: 10.0,
                y: 10.0,
                width: 10.0,
                height: 20.0,
            }),
            ..TextPiece::whole(
                &img,
                RectF {
                    x: 10.0,
                    y: 10.0,
                    width: 20.0,
                    height: 20.0,
                },
            )
        };
        let one = |p: TextPiece| TextDraw {
            pieces: vec![p],
            effect: None,
            backdrop: None,
        };
        let img = Arc::new(img);
        let mut frame = Frame::solid(100, 50, [0, 0, 255]);
        draw_text(&mut frame, &img, &one(d));
        assert_eq!(px(&frame, 15, 20), [255, 255, 255]);
        assert_eq!(px(&frame, 25, 20), [0, 0, 255], "clipped away");
        assert_eq!(px(&frame, 50, 20), [0, 0, 255]);
        let half = TextPiece {
            alpha: 0.5,
            clip: None,
            ..d
        };
        let mut frame = Frame::solid(100, 50, [0, 0, 255]);
        draw_text(&mut frame, &img, &one(half));
        let p = px(&frame, 20, 20);
        assert!(p[0].abs_diff(128) <= 1 && p[2] == 255, "{p:?}");
    }
}
