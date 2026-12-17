//! The CPU compositor.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use clipforge_core::collage::Collage;
use clipforge_core::project::{Clip, ClipSource, Motion, Quarter, RefKind};
use clipforge_core::timeline::entry_overlap;
use clipforge_core::{CropArea, Fit, MediaId, Project, Ticks, Transform};

use crate::draw::{Filter, RectF, draw_placed, draw_placed_clipped, fill};
use crate::frame::Frame;
use crate::layout::{NO_CAMERA, frame_placement};
use crate::quality::RenderQuality;
use crate::source::{SourceImage, SourceProvider};
use crate::text::{TextRenderer, draw_text, text_draw};
use crate::transition;
use clipforge_core::transform::Area;

use crate::PLACEHOLDER_RGB;
/// Scaled-picture cache entries kept per compositor.
const CACHE_ENTRIES: usize = 48;

#[derive(Clone, PartialEq, Eq, Hash)]
struct CacheKey {
    media: MediaId,
    /// Identity of the picture file (cleaned copy or original, #36).
    picture: u64,
    /// Source frame index for video, `None` for stills.
    time_key: Option<i64>,
    src_size: (u32, u32),
    frame: (u32, u32),
    fit: Fit,
    rotate: Quarter,
    crop: Option<CropArea>,
    transform: Transform,
}

/// Renders frames of a project. Keeps a small cache of scaled pictures so
/// scrubbing over a still and exporting a still's many identical frames do
/// not rescale every time. Moving pictures (Ken Burns, video) bypass the
/// cache for stills with motion.
#[derive(Default)]
pub struct Compositor {
    cache: Mutex<HashMap<CacheKey, Arc<Frame>>>,
    order: Mutex<Vec<CacheKey>>,
    text: TextRenderer,
}

impl std::fmt::Debug for Compositor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Compositor").finish()
    }
}

impl crate::FrameRenderer for Compositor {
    fn render(
        &self,
        project: &Project,
        t: Ticks,
        quality: RenderQuality,
        sources: &dyn SourceProvider,
    ) -> Frame {
        Compositor::render(self, project, t, quality, sources)
    }

    fn name(&self) -> &str {
        "cpu"
    }
}

impl Compositor {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Renders the frame at timeline time `t`: clips, then the text track
    /// on top. Beyond the clips (or for an empty project) the picture is
    /// black.
    #[must_use]
    pub fn render(
        &self,
        project: &Project,
        t: Ticks,
        quality: RenderQuality,
        sources: &dyn SourceProvider,
    ) -> Frame {
        let mut frame = self.render_clips(project, t, quality, sources);
        let size = (frame.width, frame.height);
        // Upper lanes are drawn on top.
        for item in clipforge_core::text::paint_order(&project.texts, t) {
            if let Some(img) = self.text.image(item, size)
                && let Some(d) = text_draw(item, &img, t, size)
            {
                let (img, d) = self.text.resolve(&img, d);
                draw_text(&mut frame, &img, &d);
            }
        }
        frame
    }

    fn render_clips(
        &self,
        project: &Project,
        t: Ticks,
        quality: RenderQuality,
        sources: &dyn SourceProvider,
    ) -> Frame {
        let (w, h) = quality.frame_size(project.settings.aspect);
        let Some(at) = clipforge_core::timeline::frame_at(&project.clips, t) else {
            return Frame::black(w, h);
        };
        let filter = if quality.is_preview() {
            Filter::Fast
        } else {
            Filter::Sharp
        };
        let (cur_idx, cur_local) = at.current;
        let current = &project.clips[cur_idx];
        let frame = self.render_clip(
            project,
            current,
            project.clip_rotation(current),
            cur_local,
            w,
            h,
            quality,
            sources,
        );
        let kind = current.transition_in.kind;
        if let Some((out_idx, out_local)) = at.outgoing {
            let out = &project.clips[out_idx];
            let from = self.render_clip(
                project,
                out,
                project.clip_rotation(out),
                out_local,
                w,
                h,
                quality,
                sources,
            );
            return transition::apply(kind, &from, &frame, at.progress, filter);
        }
        // The first clip, and a clip after a gap, plays its transition in
        // from black (white for the white fade).
        let opening = entry_overlap(&project.clips, cur_idx);
        if opening > Ticks::ZERO && cur_local < opening {
            #[allow(clippy::cast_precision_loss)]
            let p = cur_local.flicks() as f32 / opening.flicks() as f32;
            let from = Frame::solid(w, h, transition::opening_colour(kind));
            // Coming from a solid colour, a fade is simply a fade-in; movement
            // transitions keep their movement.
            let open_kind = if kind.is_fade() {
                clipforge_core::TransitionKind::CrossDissolve
            } else {
                kind
            };
            return transition::apply(open_kind, &from, &frame, p, filter);
        }
        frame
    }

    /// Renders a single clip (no transitions) at `local` time within it.
    /// `rotate`: the clip's rotation with its media's library fix.
    #[allow(clippy::too_many_arguments)]
    fn render_clip(
        &self,
        project: &Project,
        clip: &Clip,
        rotate: Quarter,
        local: Ticks,
        w: u32,
        h: u32,
        quality: RenderQuality,
        sources: &dyn SourceProvider,
    ) -> Frame {
        let crop = project.crop_for(clip.media, rotate);
        match &clip.source {
            ClipSource::Title { background, .. } => {
                Frame::solid(w, h, crate::title_rgb(*background))
            }
            ClipSource::Collage { collage, .. } => {
                self.render_collage(project, collage, local, w, h, quality, sources)
            }
            _ => {
                let picture = crate::picture_stamp(project, clip.media);
                self.render_picture(clip, picture, rotate, crop, local, w, h, quality, sources)
            }
        }
    }

    /// A collage: every picture cropped to its crop area into its cell, on
    /// the collage background. Videos play from their start.
    #[allow(clippy::too_many_arguments)]
    fn render_collage(
        &self,
        project: &Project,
        collage: &Collage,
        local: Ticks,
        w: u32,
        h: u32,
        quality: RenderQuality,
        sources: &dyn SourceProvider,
    ) -> Frame {
        let mut frame = Frame::solid(w, h, crate::title_rgb(collage.background));
        let filter = if quality.is_preview() {
            Filter::Fast
        } else {
            Filter::Sharp
        };
        let want_edge = quality
            .source_edge(clipforge_core::Aspect::Landscape16x9)
            .max(w.max(h));
        for (index, (id, cell)) in collage
            .slots
            .iter()
            .zip(collage.rects(f64::from(w), f64::from(h)))
            .enumerate()
        {
            let clip_rect = RectF {
                x: cell.x,
                y: cell.y,
                width: cell.width,
                height: cell.height,
            };
            let media = project.media_ref(*id);
            let src = match media.map(|m| m.kind) {
                Some(RefKind::Video) => sources.video_frame(*id, local, want_edge),
                Some(RefKind::Photo) => sources.still(*id, want_edge),
                _ => None,
            };
            let Some(src) = src else {
                fill(&mut frame, clip_rect, PLACEHOLDER_RGB);
                continue;
            };
            let framing = collage.framing_of(index);
            let rotate = media.map_or(Quarter::None, |m| m.rotate).plus(framing.turn);
            let rotated = rotate_frame(&src, rotate);
            let area = project.crop_for(*id, rotate);
            let cell_area = Area {
                x: cell.x,
                y: cell.y,
                width: cell.width,
                height: cell.height,
            };
            if let Some(p) = frame_placement(
                (rotated.width, rotated.height),
                cell_area,
                Fit::Cover,
                area,
                &framing.transform,
                NO_CAMERA,
            ) {
                draw_placed_clipped(&mut frame, &rotated, p, clip_rect, filter);
            }
        }
        frame
    }

    /// Renders a photo or video clip's picture.
    #[allow(clippy::too_many_arguments)]
    fn render_picture(
        &self,
        clip: &Clip,
        picture: u64,
        rotate: Quarter,
        crop: Option<CropArea>,
        local: Ticks,
        w: u32,
        h: u32,
        quality: RenderQuality,
        sources: &dyn SourceProvider,
    ) -> Frame {
        let want_edge = quality
            .source_edge(clipforge_core::Aspect::Landscape16x9)
            .max(w.max(h));
        let moving = clip.is_photo() && clip.motion != Motion::None;
        let transformed = clip.is_photo() && !clip.transform.is_identity();
        let (src, time_key) = match clip.source {
            ClipSource::Photo { .. } => {
                // A zoomed photo needs more source pixels to stay sharp.
                #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                let mut scale = if moving { Motion::SCALE } else { 1.0 };
                if transformed {
                    scale *= clip.transform.zoom_factor().clamp(1.0, 4.0);
                }
                let edge = if moving || transformed {
                    (f64::from(want_edge) * scale).ceil() as u32
                } else {
                    want_edge
                };
                (sources.still(clip.media, edge), None)
            }
            ClipSource::Video { in_point, .. } => {
                let t = in_point + local;
                // Quantise to milliseconds so identical requests hit the cache.
                let ms = t.flicks() / (clipforge_core::time::FLICKS_PER_SECOND / 1000);
                (sources.video_frame(clip.media, t, want_edge), Some(ms))
            }
            ClipSource::Title { .. } | ClipSource::Collage { .. } => (None, None),
        };
        let Some(src) = src else {
            return Frame::solid(w, h, PLACEHOLDER_RGB);
        };
        let filter = if quality.is_preview() {
            Filter::Fast
        } else {
            Filter::Sharp
        };
        let rotated = rotate_frame(&src, rotate);
        let camera = if moving {
            let d = clip.duration();
            #[allow(clippy::cast_precision_loss)]
            let progress = if d > Ticks::ZERO {
                local.flicks() as f64 / d.flicks() as f64
            } else {
                0.0
            };
            clip.motion.camera(progress)
        } else {
            (1.0, 0.0, 0.0)
        };
        if moving {
            return compose(&rotated, w, h, clip, crop, camera, filter);
        }
        let key = CacheKey {
            media: clip.media,
            picture,
            time_key,
            src_size: (src.width, src.height),
            frame: (w, h),
            fit: clip.fit,
            rotate,
            crop,
            transform: clip.transform,
        };
        if let Some(hit) = self.cache.lock().ok().and_then(|c| c.get(&key).cloned()) {
            return (*hit).clone();
        }
        let frame = compose(&rotated, w, h, clip, crop, camera, filter);
        self.remember(key, &frame);
        frame
    }

    fn remember(&self, key: CacheKey, frame: &Frame) {
        let (Ok(mut cache), Ok(mut order)) = (self.cache.lock(), self.order.lock()) else {
            return;
        };
        if cache.len() >= CACHE_ENTRIES && !order.is_empty() {
            let oldest = order.remove(0);
            cache.remove(&oldest);
        }
        order.push(key.clone());
        cache.insert(key, Arc::new(frame.clone()));
    }
}

/// Places `src` into a `w × h` black frame through [`frame_placement`]:
/// the clip's fit, the media's crop area, the free transform and the camera
/// `(zoom, x, y)` from [`Motion::camera`].
fn compose(
    src: &SourceImage,
    w: u32,
    h: u32,
    clip: &Clip,
    crop: Option<CropArea>,
    camera: (f64, f64, f64),
    filter: Filter,
) -> Frame {
    let target = Area {
        x: 0.0,
        y: 0.0,
        width: f64::from(w),
        height: f64::from(h),
    };
    // The free transform is for photos only.
    let transform = if clip.is_photo() {
        clip.transform
    } else {
        Transform::IDENTITY
    };
    let Some(p) = frame_placement(
        (src.width, src.height),
        target,
        clip.fit,
        crop,
        &transform,
        camera,
    ) else {
        return Frame::black(w, h);
    };
    // Fast path: the source already has the frame's size (video decoded at
    // preview size, or a still that matches) and nothing moves.
    let full = |v: f64, n: u32| (v - f64::from(n)).abs() < 1e-9;
    if (src.width, src.height) == (w, h)
        && p.rotation == 0.0
        && p.src.x == 0.0
        && p.src.y == 0.0
        && p.src.width == 1.0
        && p.src.height == 1.0
        && p.dst.x == 0.0
        && p.dst.y == 0.0
        && full(p.dst.width, w)
        && full(p.dst.height, h)
    {
        return Frame {
            width: w,
            height: h,
            rgba: src.rgba.as_ref().clone(),
        };
    }
    let mut frame = Frame::black(w, h);
    draw_placed(&mut frame, src, p, filter);
    frame
}

/// Applies a user rotation on top of the already display-rotated source.
fn rotate_frame(src: &SourceImage, q: Quarter) -> SourceImage {
    if q == Quarter::None {
        return src.clone();
    }
    let (w, h) = (src.width as usize, src.height as usize);
    let (nw, nh) = if q.swaps_dimensions() { (h, w) } else { (w, h) };
    let mut out = vec![0u8; nw * nh * 4];
    for y in 0..h {
        for x in 0..w {
            let (nx, ny) = match q {
                Quarter::Cw90 => (h - 1 - y, x),
                Quarter::Cw180 => (w - 1 - x, h - 1 - y),
                Quarter::Cw270 => (y, w - 1 - x),
                Quarter::None => (x, y),
            };
            let si = (y * w + x) * 4;
            let di = (ny * nw + nx) * 4;
            out[di..di + 4].copy_from_slice(&src.rgba[si..si + 4]);
        }
    }
    SourceImage {
        width: nw as u32,
        height: nh as u32,
        rgba: Arc::new(out),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::source::MapProvider;
    use clipforge_core::project::{MediaRef, RefKind, Transition, TransitionKind};
    use clipforge_core::{Command, Resolution};

    fn media_ref(id: MediaId) -> MediaRef {
        MediaRef::new(id, RefKind::Photo, "/p")
    }

    /// Two 3-second photos: red 4:3 and blue 16:9.
    fn scene() -> (Project, MapProvider, MediaId, MediaId) {
        let red = MediaId::new();
        let blue = MediaId::new();
        let mut provider = MapProvider::default();
        provider
            .images
            .insert(red, SourceImage::solid(400, 300, [255, 0, 0]));
        provider
            .images
            .insert(blue, SourceImage::solid(160, 90, [0, 0, 255]));
        let mut p = Project::new();
        Command::InsertClips {
            entries: vec![
                (0, Clip::photo(red, Ticks::from_seconds(3))),
                (1, Clip::photo(blue, Ticks::from_seconds(3))),
            ],
            media: vec![media_ref(red), media_ref(blue)],
        }
        .apply(&mut p)
        .unwrap();
        (p, provider, red, blue)
    }

    fn rgb(f: &Frame, x: u32, y: u32) -> [u8; 3] {
        let p = f.pixel(x, y);
        [p[0], p[1], p[2]]
    }

    #[test]
    fn collages_draw_each_picture_in_its_cell_on_the_background() {
        use clipforge_core::{Collage, CollageLayout, CollageSpacing};
        let (mut p, provider, red, blue) = scene();
        let collage = Collage {
            layout: CollageLayout::TwoSideBySide,
            slots: vec![red, blue],
            background: clipforge_core::project::TitleBackground::White,
            spacing: CollageSpacing::Wide,
            framing: Vec::new(),
        };
        Command::InsertClips {
            entries: vec![(0, Clip::collage(collage, Ticks::from_seconds(2)))],
            media: vec![],
        }
        .apply(&mut p)
        .unwrap();
        let f = Compositor::new().render(&p, Ticks::SECOND, RenderQuality::Preview, &provider);
        assert_eq!(rgb(&f, 240, 270), [255, 0, 0], "left cell is red");
        assert_eq!(rgb(&f, 720, 270), [0, 0, 255], "right cell is blue");
        assert_eq!(
            rgb(&f, 480, 270),
            crate::title_rgb(clipforge_core::project::TitleBackground::White),
            "gap"
        );
        assert_eq!(
            rgb(&f, 2, 2),
            crate::title_rgb(clipforge_core::project::TitleBackground::White),
            "margin"
        );
        // A missing picture shows the placeholder in its cell only.
        let mut missing = MapProvider::default();
        missing
            .images
            .insert(red, SourceImage::solid(400, 300, [255, 0, 0]));
        let f = Compositor::new().render(&p, Ticks::SECOND, RenderQuality::Preview, &missing);
        assert_eq!(rgb(&f, 720, 270), PLACEHOLDER_RGB);
        assert_eq!(rgb(&f, 240, 270), [255, 0, 0]);
    }

    /// A 400x300 picture, green inside `area` and red outside, as the only
    /// 3 s clip of a project whose media carries that crop area.
    fn area_scene(area: CropArea) -> (Project, MapProvider, MediaId) {
        let id = MediaId::new();
        let (w, h) = (400u32, 300u32);
        let (ax, ay, aw, ah) = area.in_pixels(f64::from(w), f64::from(h));
        let mut rgba = Vec::new();
        for y in 0..h {
            for x in 0..w {
                let (fx, fy) = (f64::from(x) + 0.5, f64::from(y) + 0.5);
                let inside = fx >= ax && fx < ax + aw && fy >= ay && fy < ay + ah;
                rgba.extend_from_slice(if inside {
                    &[0, 255, 0, 255]
                } else {
                    &[255, 0, 0, 255]
                });
            }
        }
        let mut provider = MapProvider::default();
        provider.images.insert(
            id,
            SourceImage {
                width: w,
                height: h,
                rgba: Arc::new(rgba),
            },
        );
        let mut p = Project::new();
        Command::InsertClips {
            entries: vec![(0, Clip::photo(id, Ticks::from_seconds(3)))],
            media: vec![media_ref(id)],
        }
        .apply(&mut p)
        .unwrap();
        if let Some(m) = p.media.get_mut(&id) {
            m.crop = Some(area);
        }
        (p, provider, id)
    }

    fn has_red(f: &Frame) -> bool {
        f.rgba.chunks(4).any(|px| px[0] > 100 && px[1] < 100)
    }

    fn has_black(f: &Frame) -> bool {
        f.rgba.chunks(4).any(|px| px[..3] == [0, 0, 0])
    }

    const AREA: CropArea = CropArea {
        x: 2000,
        y: 2500,
        width: 6000,
        height: 5000,
    };

    #[test]
    fn fit_inside_with_an_area_shows_only_the_area_on_bars() {
        let (p, provider, _) = area_scene(AREA);
        let f = Compositor::new().render(&p, Ticks::SECOND, RenderQuality::Preview, &provider);
        assert!(!has_red(&f), "nothing outside the area");
        assert_eq!(rgb(&f, 5, 270), [0, 0, 0], "bar");
        assert_eq!(rgb(&f, 480, 270), [0, 255, 0], "area");
    }

    #[test]
    fn fill_with_a_free_area_covers_the_frame_and_shows_the_area() {
        let area = CropArea {
            x: 2000,
            y: 3000,
            width: 6000,
            height: 4000,
        };
        let (mut p, provider, _) = area_scene(area);
        p.clips[0].fit = Fit::Cover;
        let f = Compositor::new().render(&p, Ticks::SECOND, RenderQuality::Preview, &provider);
        assert!(!has_black(&f), "frame fully covered");
        // The area is 240x120 of the picture; the window around it is 16:9,
        // so the area spans the full width and its middle rows.
        assert_eq!(rgb(&f, 3, 270), [0, 255, 0]);
        assert_eq!(rgb(&f, 956, 270), [0, 255, 0]);
        assert_eq!(rgb(&f, 3, 100), [0, 255, 0]);
        assert_eq!(rgb(&f, 956, 440), [0, 255, 0]);
    }

    #[test]
    fn a_transform_zoom_never_shows_outside_the_area() {
        let (mut p, provider, _) = area_scene(AREA);
        p.clips[0].transform.zoom = 15_000;
        let f = Compositor::new().render(&p, Ticks::SECOND, RenderQuality::Preview, &provider);
        assert!(!has_red(&f));
        assert_eq!(rgb(&f, 480, 270), [0, 255, 0]);
    }

    #[test]
    fn ken_burns_with_an_area_never_shows_outside_it() {
        for motion in [Motion::ZoomIn, Motion::ZoomOut, Motion::PanLeft] {
            for t in [0, 1_500, 2_999] {
                let (mut p, provider, _) = area_scene(AREA);
                p.clips[0].motion = motion;
                let f = Compositor::new().render(
                    &p,
                    Ticks::from_millis(t),
                    RenderQuality::Preview,
                    &provider,
                );
                assert!(!has_red(&f), "{motion:?} at {t} ms");
            }
        }
    }

    #[test]
    fn collage_cells_show_the_whole_area_inside_the_cell_only() {
        use clipforge_core::{Collage, CollageLayout, CollageSpacing};
        let (mut p, provider, id) = area_scene(AREA);
        let collage = Collage {
            layout: CollageLayout::TwoSideBySide,
            slots: vec![id, id],
            background: clipforge_core::project::TitleBackground::White,
            spacing: CollageSpacing::Wide,
            framing: Vec::new(),
        };
        Command::InsertClips {
            entries: vec![(0, Clip::collage(collage, Ticks::from_seconds(2)))],
            media: vec![],
        }
        .apply(&mut p)
        .unwrap();
        let f = Compositor::new().render(&p, Ticks::SECOND, RenderQuality::Preview, &provider);
        // Filling a cell may show a little around the area, but nothing may
        // leak out of the cell into the gap or the margin.
        let ClipSource::Collage { collage, .. } = &p.clips[0].source else {
            unreachable!()
        };
        let cells = collage.rects(960.0, 540.0);
        for y in 0..540 {
            for x in 0..960 {
                let (fx, fy) = (f64::from(x) + 0.5, f64::from(y) + 0.5);
                let in_cell = cells
                    .iter()
                    .any(|c| fx >= c.x && fx < c.x + c.width && fy >= c.y && fy < c.y + c.height);
                let c = rgb(&f, x, y);
                assert!(in_cell || !(c[0] > 100 && c[1] < 100), "({x}, {y}) leaks");
            }
        }
        assert_eq!(rgb(&f, 240, 270), [0, 255, 0]);
        assert_eq!(rgb(&f, 720, 270), [0, 255, 0]);
        assert_eq!(
            rgb(&f, 480, 270),
            crate::title_rgb(clipforge_core::project::TitleBackground::White),
            "gap"
        );
    }

    /// Two-cell collage of `a` and `b` (white background) as the only clip.
    fn framed_collage(
        slots: [MediaId; 2],
        framing: Vec<clipforge_core::collage::CellFraming>,
        provider_media: Vec<MediaRef>,
    ) -> Project {
        use clipforge_core::{Collage, CollageLayout, CollageSpacing};
        let collage = Collage {
            layout: CollageLayout::TwoSideBySide,
            slots: slots.to_vec(),
            background: clipforge_core::project::TitleBackground::White,
            spacing: CollageSpacing::Wide,
            framing,
        };
        let mut p = Project::new();
        Command::InsertClips {
            entries: vec![(0, Clip::collage(collage, Ticks::from_seconds(2)))],
            media: provider_media,
        }
        .apply(&mut p)
        .unwrap();
        p
    }

    fn cell_of(p: &Project, i: usize) -> clipforge_core::collage::CellRect {
        let ClipSource::Collage { collage, .. } = &p.clips[0].source else {
            unreachable!()
        };
        collage.rects(960.0, 540.0)[i]
    }

    fn render_preview(p: &Project, provider: &MapProvider) -> Frame {
        Compositor::new().render(p, Ticks::SECOND, RenderQuality::Preview, provider)
    }

    /// 400x300 picture, a red 100x100 block in the top-left corner, else green.
    fn marked() -> SourceImage {
        let mut rgba = Vec::new();
        for y in 0..300u32 {
            for x in 0..400u32 {
                rgba.extend_from_slice(if x < 100 && y < 100 {
                    &[255, 0, 0, 255]
                } else {
                    &[0, 255, 0, 255]
                });
            }
        }
        SourceImage {
            width: 400,
            height: 300,
            rgba: Arc::new(rgba),
        }
    }

    #[test]
    fn a_cell_turn_turns_the_picture_in_its_cell() {
        use clipforge_core::collage::CellFraming;
        let id = MediaId::new();
        let mut provider = MapProvider::default();
        provider.images.insert(id, marked());
        let turned = CellFraming {
            turn: Quarter::Cw90,
            ..CellFraming::PLAIN
        };
        let p = framed_collage([id, id], vec![turned], vec![media_ref(id)]);
        let f = render_preview(&p, &provider);
        let (a, b) = (cell_of(&p, 0), cell_of(&p, 1));
        // Cell 0 turned clockwise: the marked corner is at its top right.
        let (tr_x, tr_y) = ((a.x + a.width - 6.0) as u32, (a.y + 6.0) as u32);
        let (tl_x, tl_y) = ((a.x + 6.0) as u32, (a.y + 6.0) as u32);
        assert_eq!(rgb(&f, tr_x, tr_y), [255, 0, 0], "marked corner top right");
        assert_eq!(rgb(&f, tl_x, tl_y), [0, 255, 0], "top left is plain");
        // Cell 1 is untouched: the marked corner stays top left.
        assert_eq!(rgb(&f, (b.x + 6.0) as u32, (b.y + 6.0) as u32), [255, 0, 0]);
    }

    #[test]
    fn a_zoomed_out_cell_shows_the_background_around_the_picture() {
        use clipforge_core::collage::CellFraming;
        let id = MediaId::new();
        let mut provider = MapProvider::default();
        provider
            .images
            .insert(id, SourceImage::solid(400, 300, [255, 0, 0]));
        let framing = CellFraming {
            transform: clipforge_core::Transform {
                zoom: 5_000,
                ..clipforge_core::Transform::IDENTITY
            },
            ..CellFraming::PLAIN
        };
        let p = framed_collage([id, id], vec![framing], vec![media_ref(id)]);
        let f = render_preview(&p, &provider);
        let c = cell_of(&p, 0);
        let white = crate::title_rgb(clipforge_core::project::TitleBackground::White);
        assert_eq!(
            rgb(
                &f,
                (c.x + c.width / 2.0) as u32,
                (c.y + c.height / 2.0) as u32
            ),
            [255, 0, 0]
        );
        assert_eq!(
            rgb(&f, (c.x + 4.0) as u32, (c.y + c.height / 2.0) as u32),
            white,
            "left of the picture, inside the cell"
        );
        assert_eq!(
            rgb(&f, (c.x + c.width / 2.0) as u32, (c.y + 4.0) as u32),
            white,
            "above the picture"
        );
    }

    #[test]
    fn a_zoomed_in_offset_cell_never_paints_outside_its_cell() {
        use clipforge_core::collage::CellFraming;
        let id = MediaId::new();
        let mut provider = MapProvider::default();
        provider
            .images
            .insert(id, SourceImage::solid(400, 300, [255, 0, 0]));
        let framing = CellFraming {
            transform: clipforge_core::Transform {
                zoom: 20_000,
                x: 3_000,
                y: -2_000,
                ..clipforge_core::Transform::IDENTITY
            },
            ..CellFraming::PLAIN
        };
        let media = vec![media_ref(id)];
        let framed = framed_collage([id, id], vec![framing], media.clone());
        let plain = framed_collage([id, id], vec![], media);
        // Compare with the same collage whose first cell is a placeholder.
        let f = render_preview(&framed, &provider);
        let mut missing = MapProvider::default();
        missing
            .images
            .insert(id, SourceImage::solid(400, 300, [255, 0, 0]));
        let g = render_preview(&plain, &provider);
        let c = cell_of(&framed, 0);
        for y in 0..540u32 {
            for x in 0..960u32 {
                let (fx, fy) = (f64::from(x) + 0.5, f64::from(y) + 0.5);
                let inside = fx >= c.x && fx < c.x + c.width && fy >= c.y && fy < c.y + c.height;
                if !inside {
                    assert_eq!(rgb(&f, x, y), rgb(&g, x, y), "({x}, {y}) changed");
                }
            }
        }
    }

    #[test]
    fn a_cell_transform_is_relative_to_the_crop_area() {
        use clipforge_core::collage::CellFraming;
        // Green inside AREA, red outside. Zoomed to 50 % the area (not the
        // whole picture) is what shrinks: the centre stays green and no red
        // appears inside the cell except nothing (the area is filled first).
        let (p0, provider, id) = area_scene(AREA);
        drop(p0);
        let framing = CellFraming {
            transform: clipforge_core::Transform {
                zoom: 5_000,
                ..clipforge_core::Transform::IDENTITY
            },
            ..CellFraming::PLAIN
        };
        let mut p = framed_collage([id, id], vec![framing], vec![media_ref(id)]);
        if let Some(m) = p.media.get_mut(&id) {
            m.crop = Some(AREA);
        }
        let f = render_preview(&p, &provider);
        let c = cell_of(&p, 0);
        let white = crate::title_rgb(clipforge_core::project::TitleBackground::White);
        let centre = ((c.x + c.width / 2.0) as u32, (c.y + c.height / 2.0) as u32);
        assert_eq!(rgb(&f, centre.0, centre.1), [0, 255, 0]);
        assert_eq!(rgb(&f, (c.x + 4.0) as u32, centre.1), white);
        // The other cell, unframed, still fills with the area.
        let o = cell_of(&p, 1);
        assert_eq!(
            rgb(
                &f,
                (o.x + o.width / 2.0) as u32,
                (o.y + o.height / 2.0) as u32
            ),
            [0, 255, 0]
        );
    }

    #[test]
    fn a_turned_video_cell_turns_the_frame() {
        use clipforge_core::collage::CellFraming;
        let id = MediaId::new();
        let mut provider = MapProvider::default();
        provider.images.insert(id, marked());
        let mut m = MediaRef::new(id, RefKind::Video, "/v");
        m.rotate = Quarter::None;
        let turned = CellFraming {
            turn: Quarter::Cw180,
            ..CellFraming::PLAIN
        };
        let p = framed_collage([id, id], vec![turned], vec![m]);
        let f = Compositor::new().render(&p, Ticks::SECOND, RenderQuality::Preview, &provider);
        let (a, b) = (cell_of(&p, 0), cell_of(&p, 1));
        // Turned half a turn: the marked corner is at the bottom right.
        assert_eq!(
            rgb(
                &f,
                (a.x + a.width - 6.0) as u32,
                (a.y + a.height - 6.0) as u32
            ),
            [255, 0, 0]
        );
        assert_eq!(rgb(&f, (b.x + 6.0) as u32, (b.y + 6.0) as u32), [255, 0, 0]);
    }

    #[test]
    fn fill_frame_follows_the_crop_area() {
        let (mut p, _, red, _) = scene();
        // Top half red, bottom half green, portrait: filling a landscape
        // frame around a crop area near the top shows red only.
        let mut rgba = Vec::new();
        for y in 0..400 {
            for _ in 0..300 {
                rgba.extend_from_slice(if y < 200 {
                    &[255, 0, 0, 255]
                } else {
                    &[0, 255, 0, 255]
                });
            }
        }
        let mut provider = MapProvider::default();
        provider.images.insert(
            red,
            SourceImage {
                width: 300,
                height: 400,
                rgba: Arc::new(rgba),
            },
        );
        p.clips.truncate(1);
        p.clips[0].fit = Fit::Cover;
        let c = Compositor::new();
        let centred = c.render(&p, Ticks::SECOND, RenderQuality::Preview, &provider);
        assert_eq!(
            rgb(&centred, 480, 500),
            [0, 255, 0],
            "centre crop reaches the green half"
        );
        p.media.get_mut(&red).unwrap().crop = Some(CropArea {
            x: 0,
            y: 0,
            width: 10_000,
            height: 3_000,
        });
        let focused = c.render(&p, Ticks::SECOND, RenderQuality::Preview, &provider);
        assert_eq!(
            rgb(&focused, 480, 500),
            [255, 0, 0],
            "the area keeps the top"
        );
    }

    #[test]
    fn contain_shows_bars_and_cover_fills() {
        let (mut p, provider, _, _) = scene();
        let c = Compositor::new();
        let f = c.render(&p, Ticks::SECOND, RenderQuality::Preview, &provider);
        assert_eq!((f.width, f.height), (960, 540));
        assert_eq!(rgb(&f, 480, 270), [255, 0, 0], "centre is the photo");
        assert_eq!(rgb(&f, 10, 270), [0, 0, 0], "pillarbox left");
        assert_eq!(rgb(&f, 949, 270), [0, 0, 0], "pillarbox right");
        assert_eq!(rgb(&f, 480, 2), [255, 0, 0], "full height");

        Command::SetFit {
            indices: vec![0],
            fit: Fit::Cover,
        }
        .apply(&mut p)
        .unwrap();
        let f = c.render(&p, Ticks::SECOND, RenderQuality::Preview, &provider);
        assert_eq!(rgb(&f, 10, 270), [255, 0, 0]);
        assert_eq!(rgb(&f, 949, 2), [255, 0, 0]);
    }

    #[test]
    fn same_aspect_source_fills_exactly_and_full_quality_sizes() {
        let (p, provider, _, _) = scene();
        let c = Compositor::new();
        let f = c.render(
            &p,
            Ticks::from_seconds(4),
            RenderQuality::Full(Resolution::FullHd),
            &provider,
        );
        assert_eq!((f.width, f.height), (1920, 1080));
        for (x, y) in [(0, 0), (1919, 1079), (960, 540)] {
            assert_eq!(rgb(&f, x, y), [0, 0, 255]);
        }
    }

    #[test]
    fn missing_source_gives_placeholder_and_end_is_black() {
        let (p, _, _, _) = scene();
        let c = Compositor::new();
        let f = c.render(
            &p,
            Ticks::SECOND,
            RenderQuality::Preview,
            &MapProvider::default(),
        );
        assert_eq!(rgb(&f, 480, 270), PLACEHOLDER_RGB);
        let f = c.render(
            &p,
            Ticks::from_seconds(60),
            RenderQuality::Preview,
            &MapProvider::default(),
        );
        assert_eq!(f, Frame::black(960, 540));
        let f = c.render(
            &Project::new(),
            Ticks::ZERO,
            RenderQuality::Preview,
            &MapProvider::default(),
        );
        assert_eq!(f, Frame::black(960, 540));
    }

    #[test]
    fn cross_dissolve_blends_midway() {
        let (mut p, provider, _, _) = scene();
        Command::SetTransition {
            indices: vec![1],
            transition: Transition {
                kind: TransitionKind::CrossDissolve,
                duration: Ticks::from_seconds(1),
            },
        }
        .apply(&mut p)
        .unwrap();
        let c = Compositor::new();
        // Overlap is 2.0..3.0; midpoint 2.5.
        let f = c.render(
            &p,
            Ticks::from_millis(2_500),
            RenderQuality::Preview,
            &provider,
        );
        let px = rgb(&f, 480, 270);
        assert!(
            (120..=136).contains(&px[0]) && px[1] == 0 && (120..=136).contains(&px[2]),
            "{px:?}"
        );
        let f = c.render(
            &p,
            Ticks::from_millis(2_000),
            RenderQuality::Preview,
            &provider,
        );
        assert_eq!(rgb(&f, 480, 270), [255, 0, 0]);
        let f = c.render(
            &p,
            Ticks::from_millis(3_000),
            RenderQuality::Preview,
            &provider,
        );
        assert_eq!(rgb(&f, 480, 270), [0, 0, 255]);
    }

    #[test]
    fn fade_through_black_is_black_in_the_middle_and_fades_in_at_start() {
        let (mut p, provider, _, _) = scene();
        let t = Transition {
            kind: TransitionKind::FadeThroughBlack,
            duration: Ticks::from_seconds(1),
        };
        Command::SetTransition {
            indices: vec![0, 1],
            transition: t,
        }
        .apply(&mut p)
        .unwrap();
        let c = Compositor::new();
        let f = c.render(
            &p,
            Ticks::from_millis(2_500),
            RenderQuality::Preview,
            &provider,
        );
        assert_eq!(rgb(&f, 480, 270), [0, 0, 0]);
        let f = c.render(
            &p,
            Ticks::from_millis(2_250),
            RenderQuality::Preview,
            &provider,
        );
        let px = rgb(&f, 480, 270);
        assert!(px[0] > 100 && px[0] < 156 && px[2] == 0, "{px:?}");
        // Start of the show fades in from black.
        let f = c.render(&p, Ticks::ZERO, RenderQuality::Preview, &provider);
        assert_eq!(rgb(&f, 480, 270), [0, 0, 0]);
        let f = c.render(
            &p,
            Ticks::from_millis(500),
            RenderQuality::Preview,
            &provider,
        );
        let px = rgb(&f, 480, 270);
        assert!(px[0] > 100 && px[0] < 156, "{px:?}");
    }

    #[test]
    fn first_clip_plays_its_transition_in_from_black_or_white() {
        let (mut p, provider, _, _) = scene();
        let t = Transition {
            kind: TransitionKind::FadeThroughWhite,
            duration: Ticks::from_seconds(1),
        };
        Command::SetTransition {
            indices: vec![0],
            transition: t,
        }
        .apply(&mut p)
        .unwrap();
        let c = Compositor::new();
        assert_eq!(
            rgb(
                &c.render(&p, Ticks::ZERO, RenderQuality::Preview, &provider),
                480,
                270
            ),
            [255, 255, 255]
        );
        let half = rgb(
            &c.render(
                &p,
                Ticks::from_millis(500),
                RenderQuality::Preview,
                &provider,
            ),
            480,
            270,
        );
        assert!(
            half[0] == 255 && (120..=136).contains(&half[1]),
            "half way from white to red: {half:?}"
        );
        // A slide pushes the first picture in over black from the right.
        let t = Transition {
            kind: TransitionKind::SlideLeft,
            duration: Ticks::from_seconds(1),
        };
        Command::SetTransition {
            indices: vec![0],
            transition: t,
        }
        .apply(&mut p)
        .unwrap();
        let f = c.render(
            &p,
            Ticks::from_millis(500),
            RenderQuality::Preview,
            &provider,
        );
        assert_eq!(rgb(&f, 100, 270), [0, 0, 0], "left still black");
        assert_eq!(
            rgb(&f, 700, 270),
            [255, 0, 0],
            "picture coming in on the right"
        );
        assert_eq!(
            rgb(
                &c.render(
                    &p,
                    Ticks::from_seconds(2),
                    RenderQuality::Preview,
                    &provider
                ),
                480,
                270
            ),
            [255, 0, 0]
        );
    }

    #[test]
    fn ken_burns_moves_the_camera_over_the_clip() {
        // Horizontal gradient source: red channel encodes the x position.
        let id = MediaId::new();
        let mut rgba = Vec::new();
        for _y in 0..90 {
            for x in 0..160u32 {
                #[allow(clippy::cast_possible_truncation)]
                rgba.extend_from_slice(&[(x * 255 / 159) as u8, 0, 0, 255]);
            }
        }
        let mut provider = MapProvider::default();
        provider.images.insert(
            id,
            SourceImage {
                width: 160,
                height: 90,
                rgba: Arc::new(rgba),
            },
        );
        let mut p = Project::new();
        Command::InsertClips {
            entries: vec![(0, Clip::photo(id, Ticks::from_seconds(4)))],
            media: vec![media_ref(id)],
        }
        .apply(&mut p)
        .unwrap();
        let c = Compositor::new();
        let left_edge = |p: &Project, t: Ticks| {
            rgb(&c.render(p, t, RenderQuality::Preview, &provider), 0, 270)[0]
        };
        let right_edge = |p: &Project, t: Ticks| {
            rgb(&c.render(p, t, RenderQuality::Preview, &provider), 959, 270)[0]
        };

        assert!(
            left_edge(&p, Ticks::ZERO) < 5,
            "no motion: whole picture visible"
        );
        Command::SetMotion {
            indices: vec![0],
            motion: Motion::ZoomIn,
        }
        .apply(&mut p)
        .unwrap();
        assert!(left_edge(&p, Ticks::ZERO) < 5, "zoom in starts wide");
        let late = left_edge(&p, Ticks::from_millis(3_999));
        assert!(
            (12..=30).contains(&late),
            "zoomed in by ~15 %: left edge shows x≈7 %: {late}"
        );

        Command::SetMotion {
            indices: vec![0],
            motion: Motion::PanLeft,
        }
        .apply(&mut p)
        .unwrap();
        let start = left_edge(&p, Ticks::ZERO);
        let end = left_edge(&p, Ticks::from_millis(3_999));
        assert!(start > end + 10, "camera travels left: {start} -> {end}");
        assert!(
            right_edge(&p, Ticks::from_millis(3_999)) < 250,
            "right part cropped at the end"
        );
        // Every moving frame is a fresh render (no stale cache hit).
        assert_ne!(
            left_edge(&p, Ticks::from_seconds(1)),
            left_edge(&p, Ticks::from_seconds(3))
        );
    }

    #[test]
    fn rotation_swaps_orientation() {
        let (mut p, provider, _, _) = scene();
        Command::SetRotate {
            indices: vec![0],
            rotate: Quarter::Cw90,
        }
        .apply(&mut p)
        .unwrap();
        let c = Compositor::new();
        let f = c.render(&p, Ticks::SECOND, RenderQuality::Preview, &provider);
        // 4:3 rotated becomes 3:4 portrait: taller than wide, so pillarboxed narrower.
        assert_eq!(rgb(&f, 480, 270), [255, 0, 0]);
        assert_eq!(rgb(&f, 200, 270), [0, 0, 0]);
        let src = SourceImage {
            width: 2,
            height: 1,
            rgba: Arc::new(vec![1, 1, 1, 255, 2, 2, 2, 255]),
        };
        let r = rotate_frame(&src, Quarter::Cw90);
        assert_eq!((r.width, r.height), (1, 2));
        assert_eq!(&r.rgba[..4], &[1, 1, 1, 255]);
        assert_eq!(&r.rgba[4..], &[2, 2, 2, 255]);
    }

    struct TimedProvider {
        asked: std::sync::Mutex<Vec<Ticks>>,
    }

    impl SourceProvider for TimedProvider {
        fn still(&self, _: MediaId, _: u32) -> Option<SourceImage> {
            None
        }
        fn video_frame(&self, _: MediaId, t: Ticks, _: u32) -> Option<SourceImage> {
            self.asked.lock().unwrap().push(t);
            // Encode the second in the red channel so frames differ.
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            Some(SourceImage::solid(
                16,
                9,
                [(t.as_seconds_f64() * 10.0) as u8, 0, 0],
            ))
        }
    }

    #[test]
    fn video_clips_ask_for_frames_at_trimmed_source_time() {
        let id = MediaId::new();
        let mut p = Project::new();
        let mut m = media_ref(id);
        m.kind = RefKind::Video;
        m.duration = Some(Ticks::from_seconds(10));
        let mut clip = Clip::video(id, Ticks::from_seconds(10));
        clip.source = clipforge_core::ClipSource::Video {
            in_point: Ticks::from_seconds(2),
            out_point: Ticks::from_seconds(5),
        };
        Command::InsertClips {
            entries: vec![(0, clip)],
            media: vec![m],
        }
        .apply(&mut p)
        .unwrap();
        let provider = TimedProvider {
            asked: std::sync::Mutex::new(Vec::new()),
        };
        let c = Compositor::new();
        let f1 = c.render(&p, Ticks::SECOND, RenderQuality::Preview, &provider);
        let f2 = c.render(
            &p,
            Ticks::from_seconds(2),
            RenderQuality::Preview,
            &provider,
        );
        assert_eq!(
            provider.asked.lock().unwrap().as_slice(),
            [Ticks::from_seconds(3), Ticks::from_seconds(4)]
        );
        assert_ne!(
            f1, f2,
            "different source times are not served from the still cache"
        );
        assert_eq!(rgb(&f1, 480, 270), [30, 0, 0]);
    }

    #[test]
    fn a_cleaned_copy_shows_on_the_same_compositor() {
        let (mut p, mut provider, red, _) = scene();
        let c = Compositor::new();
        let before = c.render(&p, Ticks::SECOND, RenderQuality::Preview, &provider);
        provider
            .images
            .insert(red, SourceImage::solid(400, 300, [0, 255, 0]));
        p.media.get_mut(&red).unwrap().cleaned = Some("/cleaned.png".into());
        let after = c.render(&p, Ticks::SECOND, RenderQuality::Preview, &provider);
        assert_ne!(before, after);
        let (w, h) = (after.width / 2, after.height / 2);
        assert_eq!(rgb(&after, w, h), [0, 255, 0]);
    }

    #[test]
    fn cache_returns_identical_frames() {
        let (p, provider, _, _) = scene();
        let c = Compositor::new();
        let a = c.render(&p, Ticks::SECOND, RenderQuality::Preview, &provider);
        let b = c.render(
            &p,
            Ticks::from_seconds(2),
            RenderQuality::Preview,
            &provider,
        );
        assert_eq!(a, b);
        assert_eq!(c.cache.lock().unwrap().len(), 1);
        assert_eq!(crate::layout::place(0, 0, 10, 10, Fit::Contain).width, 0);
    }

    // ---- free transform (ADR-0021) ----

    const RED: [u8; 3] = [255, 0, 0];
    const GREEN: [u8; 3] = [0, 255, 0];
    const BLUE: [u8; 3] = [0, 0, 255];
    const YELLOW: [u8; 3] = [255, 255, 0];
    const BLACK: [u8; 3] = [0, 0, 0];

    fn image(w: u32, h: u32, colour: impl Fn(u32, u32) -> [u8; 3]) -> SourceImage {
        let mut rgba = Vec::new();
        for y in 0..h {
            for x in 0..w {
                let c = colour(x, y);
                rgba.extend_from_slice(&[c[0], c[1], c[2], 255]);
            }
        }
        SourceImage {
            width: w,
            height: h,
            rgba: Arc::new(rgba),
        }
    }

    /// Top-left red, top-right green, bottom-left blue, bottom-right yellow.
    fn quadrants(w: u32, h: u32) -> SourceImage {
        image(w, h, |x, y| match (x < w / 2, y < h / 2) {
            (true, true) => RED,
            (false, true) => GREEN,
            (true, false) => BLUE,
            (false, false) => YELLOW,
        })
    }

    /// Red with the middle half (both ways) blue.
    fn target(w: u32, h: u32) -> SourceImage {
        image(w, h, |x, y| {
            if (w / 4..w * 3 / 4).contains(&x) && (h / 4..h * 3 / 4).contains(&y) {
                BLUE
            } else {
                RED
            }
        })
    }

    /// One 3-second photo `src` with the given look.
    fn one_photo(src: SourceImage, fit: Fit, transform: Transform) -> (Project, MapProvider) {
        let id = MediaId::new();
        let mut provider = MapProvider::default();
        provider.images.insert(id, src);
        let mut clip = Clip::photo(id, Ticks::from_seconds(3));
        clip.fit = fit;
        clip.transform = transform;
        let mut p = Project::new();
        Command::InsertClips {
            entries: vec![(0, clip)],
            media: vec![media_ref(id)],
        }
        .apply(&mut p)
        .unwrap();
        (p, provider)
    }

    fn preview(p: &Project, provider: &MapProvider, t: Ticks) -> Frame {
        Compositor::new().render(p, t, RenderQuality::Preview, provider)
    }

    fn near(a: [u8; 3], b: [u8; 3], tolerance: u8) -> bool {
        a.iter().zip(b).all(|(x, y)| x.abs_diff(y) <= tolerance)
    }

    fn zoom(zoom: u32) -> Transform {
        Transform {
            zoom,
            ..Transform::IDENTITY
        }
    }

    #[test]
    fn identity_transform_renders_exactly_as_before() {
        for fit in [Fit::Contain, Fit::Cover] {
            let src = quadrants(400, 300);
            let (p, provider) = one_photo(src.clone(), fit, Transform::IDENTITY);
            let f = preview(&p, &provider, Ticks::SECOND);
            let r = crate::layout::place(src.width, src.height, 960, 540, fit);
            let rect = crate::draw::RectF {
                x: r.x as f64,
                y: r.y as f64,
                width: f64::from(r.width),
                height: f64::from(r.height),
            };
            let mut old = Frame::black(960, 540);
            crate::draw::draw(&mut old, &src, rect, Filter::Fast);
            assert_eq!(f.rgba, old.rgba);
        }
    }

    #[test]
    fn zoomed_photo_shows_the_centre_larger() {
        let (p, provider) = one_photo(target(320, 180), Fit::Cover, Transform::IDENTITY);
        let plain = preview(&p, &provider, Ticks::SECOND);
        assert_eq!(rgb(&plain, 10, 10), RED);
        let (p, provider) = one_photo(target(320, 180), Fit::Cover, zoom(20_000));
        let f = preview(&p, &provider, Ticks::SECOND);
        for (x, y) in [(10, 10), (949, 10), (10, 529), (949, 529), (480, 270)] {
            assert_eq!(rgb(&f, x, y), BLUE, "({x}, {y}) shows the inner part");
        }
    }

    #[test]
    fn offset_photo_leaves_black_where_uncovered() {
        let t = Transform {
            x: 5_000,
            ..Transform::IDENTITY
        };
        let (p, provider) = one_photo(quadrants(320, 180), Fit::Cover, t);
        let f = preview(&p, &provider, Ticks::SECOND);
        assert_eq!(rgb(&f, 100, 100), BLACK);
        assert_eq!(rgb(&f, 100, 400), BLACK);
        assert_eq!(rgb(&f, 700, 100), RED, "picture now starts at x = 480");
        assert_eq!(rgb(&f, 950, 400), BLUE);
    }

    #[test]
    fn cropped_edges_are_black() {
        let t = Transform {
            crop: clipforge_core::Crop {
                left: 2_500,
                ..clipforge_core::Crop::default()
            },
            ..Transform::IDENTITY
        };
        let src = quadrants(320, 180);
        let (p, provider) = one_photo(src.clone(), Fit::Cover, t);
        let f = preview(&p, &provider, Ticks::SECOND);
        let (p, provider) = one_photo(src, Fit::Cover, Transform::IDENTITY);
        let plain = preview(&p, &provider, Ticks::SECOND);
        assert_eq!(rgb(&f, 100, 100), BLACK);
        assert_eq!(rgb(&f, 100, 400), BLACK);
        for (x, y) in [(300, 100), (600, 100), (800, 400), (400, 400), (950, 20)] {
            assert!(
                near(rgb(&f, x, y), rgb(&plain, x, y), 2),
                "({x}, {y}) unchanged"
            );
        }
    }

    #[test]
    fn turned_photo_puts_corners_where_the_placement_says() {
        let t = Transform {
            zoom: 4_000,
            angle: 4_500,
            ..Transform::IDENTITY
        };
        let (p, provider) = one_photo(quadrants(320, 180), Fit::Contain, t);
        let f = preview(&p, &provider, Ticks::SECOND);
        let target = clipforge_core::transform::Area {
            x: 0.0,
            y: 0.0,
            width: 960.0,
            height: 540.0,
        };
        let pl = crate::layout::frame_placement(
            (320, 180),
            target,
            Fit::Contain,
            None,
            &t,
            (1.0, 0.0, 0.0),
        )
        .unwrap();
        let (cx, cy) = pl.dst.centre();
        assert_ne!(rgb(&f, cx as u32 + 20, cy as u32 + 20), BLACK);
        for (kx, ky) in pl.corners() {
            let (dx, dy) = (kx - cx, ky - cy);
            let len = dx.hypot(dy);
            let inside = (kx - dx / len * 8.0, ky - dy / len * 8.0);
            let outside = (kx + dx / len * 8.0, ky + dy / len * 8.0);
            assert_ne!(
                rgb(&f, inside.0 as u32, inside.1 as u32),
                BLACK,
                "inside {kx},{ky}"
            );
            assert_eq!(
                rgb(&f, outside.0 as u32, outside.1 as u32),
                BLACK,
                "outside {kx},{ky}"
            );
        }
    }

    #[test]
    fn quarter_turn_and_free_angle_add_up() {
        let src = quadrants(200, 200);
        let (mut p, provider) = one_photo(src.clone(), Fit::Contain, Transform::IDENTITY);
        p.clips[0].rotate = Quarter::Cw180;
        let reference = preview(&p, &provider, Ticks::SECOND);
        let (mut p, provider) = one_photo(
            src,
            Fit::Contain,
            Transform {
                angle: 9_000,
                ..Transform::IDENTITY
            },
        );
        p.clips[0].rotate = Quarter::Cw90;
        let f = preview(&p, &provider, Ticks::SECOND);
        for x in [300, 420, 540, 660] {
            for y in [60, 150, 390, 480] {
                assert!(
                    near(rgb(&f, x, y), rgb(&reference, x, y), 2),
                    "({x}, {y}): {:?} vs {:?}",
                    rgb(&f, x, y),
                    rgb(&reference, x, y)
                );
            }
        }
        assert_eq!(rgb(&f, 100, 270), BLACK, "outside the square");
    }

    fn blue_run(f: &Frame) -> usize {
        (0..f.width).filter(|&x| rgb(f, x, 270) == BLUE).count()
    }

    #[test]
    fn ken_burns_plays_on_top_of_the_transform() {
        let (mut p, provider) = one_photo(target(320, 180), Fit::Cover, zoom(5_000));
        let still = preview(&p, &provider, Ticks::SECOND);
        let wide = blue_run(&still);
        assert!((238..=242).contains(&wide), "half of the half: {wide}");
        p.clips[0].motion = Motion::ZoomIn;
        let start = preview(&p, &provider, Ticks::ZERO);
        assert_eq!(start.rgba, still.rgba, "progress 0 is the still transform");
        let end = preview(&p, &provider, Ticks::from_millis(2_999));
        let big = blue_run(&end) as f64;
        assert!(
            (big / wide as f64 - Motion::SCALE).abs() < 0.02,
            "1.15x larger: {wide} -> {big}"
        );
        // About the frame centre.
        assert_eq!(rgb(&end, 480, 270), BLUE);
        assert_eq!(rgb(&end, 480 - 140, 270), RED);
    }

    #[test]
    fn transformed_still_frames_are_cached_per_transform() {
        let id = MediaId::new();
        let mut provider = MapProvider::default();
        provider.images.insert(id, quadrants(320, 180));
        let mut a = Clip::photo(id, Ticks::from_seconds(2));
        a.transform = zoom(20_000);
        let mut b = a.clone();
        let mut p = Project::new();
        Command::InsertClips {
            entries: vec![(0, a.clone()), (1, b.clone())],
            media: vec![media_ref(id)],
        }
        .apply(&mut p)
        .unwrap();
        let c = Compositor::new();
        let f1 = c.render(&p, Ticks::SECOND, RenderQuality::Preview, &provider);
        let f2 = c.render(
            &p,
            Ticks::from_seconds(3),
            RenderQuality::Preview,
            &provider,
        );
        assert_eq!(f1.rgba, f2.rgba);
        assert_eq!(
            c.cache.lock().unwrap().len(),
            1,
            "same transform: one entry"
        );
        let again = c.render(&p, Ticks::SECOND, RenderQuality::Preview, &provider);
        assert_eq!(again.rgba, f1.rgba);
        assert_eq!(c.cache.lock().unwrap().len(), 1, "a hit adds nothing");

        b.transform = zoom(30_000);
        p.clips[1] = b;
        let f3 = c.render(
            &p,
            Ticks::from_seconds(3),
            RenderQuality::Preview,
            &provider,
        );
        assert_ne!(f3.rgba, f1.rgba);
        assert_eq!(c.cache.lock().unwrap().len(), 2);
    }

    #[test]
    fn fit_inside_and_fill_frame_keep_the_transform_values() {
        // Red grows from 0 to 255 along x.
        let ramp = image(400, 300, |x, _| [(x * 255 / 399) as u8, 0, 0]);
        let red_at = |fit| {
            let (p, provider) = one_photo(ramp.clone(), fit, zoom(20_000));
            f64::from(rgb(&preview(&p, &provider, Ticks::SECOND), 0, 270)[0])
        };
        // Contain: the frame shows the middle two thirds of the picture
        // width, Cover: the middle half.
        let inside = red_at(Fit::Contain);
        let fill = red_at(Fit::Cover);
        assert!((inside - 255.0 / 6.0).abs() < 4.0, "{inside}");
        assert!((fill - 255.0 / 4.0).abs() < 4.0, "{fill}");
    }
}
