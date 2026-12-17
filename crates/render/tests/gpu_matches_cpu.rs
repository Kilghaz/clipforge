//! The GPU compositor must produce the same picture as the CPU compositor
//! (within resampling tolerance) for every kind of scene. Skipped with a
//! message on machines without a usable GPU adapter.

#![allow(
    clippy::unwrap_used,
    clippy::print_stderr,
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation
)]

use std::sync::{Arc, OnceLock};

use clipforge_core::project::{MediaRef, RefKind, Transition, TransitionKind};
use clipforge_core::{
    Aspect, Clip, ClipSource, Command, Crop, Fit, MediaId, Motion, Project, Quarter, Resolution,
    Ticks,
};
use clipforge_render::source::MapProvider;
use clipforge_render::{
    Compositor, Frame, FrameRenderer, GpuCompositor, RenderQuality, SourceImage, SourceProvider,
};

fn gpu() -> Option<&'static GpuCompositor> {
    static GPU: OnceLock<Option<GpuCompositor>> = OnceLock::new();
    let g = GPU.get_or_init(GpuCompositor::new).as_ref();
    if g.is_none() {
        eprintln!("no GPU adapter; skipping GPU comparison");
    }
    g
}

/// Smooth gradient with a distinct tint per image, so resampling filters
/// agree closely and any geometry error shows up as a large difference.
fn gradient(w: u32, h: u32, tint: u8) -> SourceImage {
    let mut rgba = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            rgba.extend_from_slice(&[
                (x * 255 / w.max(1)) as u8,
                (y * 255 / h.max(1)) as u8,
                tint,
                255,
            ]);
        }
    }
    SourceImage {
        width: w,
        height: h,
        rgba: Arc::new(rgba),
    }
}

fn media(id: MediaId, kind: RefKind) -> MediaRef {
    MediaRef {
        duration: (kind == RefKind::Video).then(|| Ticks::from_seconds(10)),
        ..MediaRef::new(id, kind, "/m")
    }
}

/// Two 4-second photos (4:3 and 3:4) with a one-second transition.
fn scene(kind: TransitionKind) -> (Project, MapProvider) {
    let (a, b) = (MediaId::new(), MediaId::new());
    let mut provider = MapProvider::default();
    provider.images.insert(a, gradient(800, 600, 40));
    provider.images.insert(b, gradient(600, 800, 200));
    let mut second = Clip::photo(b, Ticks::from_seconds(4));
    second.transition_in = Transition {
        kind,
        duration: Ticks::SECOND,
    };
    let mut p = Project::new();
    Command::InsertClips {
        entries: vec![(0, Clip::photo(a, Ticks::from_seconds(4))), (1, second)],
        media: vec![media(a, RefKind::Photo), media(b, RefKind::Photo)],
    }
    .apply(&mut p)
    .unwrap();
    (p, provider)
}

/// Mean absolute channel difference and share of pixels off by more than 24.
fn diff(a: &Frame, b: &Frame) -> (f64, f64) {
    assert_eq!((a.width, a.height), (b.width, b.height));
    let mut sum = 0u64;
    let mut bad = 0u64;
    for (pa, pb) in a
        .rgba
        .as_chunks::<4>()
        .0
        .iter()
        .zip(b.rgba.as_chunks::<4>().0)
    {
        let d = (0..3)
            .map(|c| i32::from(pa[c]).abs_diff(i32::from(pb[c])))
            .max()
            .unwrap_or(0);
        sum += u64::from(d);
        if d > 24 {
            bad += 1;
        }
    }
    let n = (a.width * a.height) as f64;
    (sum as f64 / n, bad as f64 / n)
}

fn assert_same(label: &str, p: &Project, t: Ticks, q: RenderQuality, sources: &dyn SourceProvider) {
    let Some(g) = gpu() else { return };
    let cpu = Compositor::new().render(p, t, q, sources);
    let gpu = g.render(p, t, q, sources);
    let (mean, bad) = diff(&cpu, &gpu);
    assert!(
        mean < 3.0 && bad < 0.02,
        "{label}: mean diff {mean:.2}, {:.2} % pixels off",
        bad * 100.0
    );
}

#[test]
fn stills_fit_cover_and_rotation_match() {
    let (mut p, provider) = scene(TransitionKind::Cut);
    assert_same(
        "contain",
        &p,
        Ticks::SECOND,
        RenderQuality::Preview,
        &provider,
    );
    assert_same(
        "contain portrait",
        &p,
        Ticks::from_seconds(6),
        RenderQuality::Preview,
        &provider,
    );
    Command::SetFit {
        indices: vec![0, 1],
        fit: Fit::Cover,
    }
    .apply(&mut p)
    .unwrap();
    assert_same(
        "cover",
        &p,
        Ticks::SECOND,
        RenderQuality::Preview,
        &provider,
    );
    Command::SetRotate {
        indices: vec![0],
        rotate: Quarter::Cw90,
    }
    .apply(&mut p)
    .unwrap();
    assert_same(
        "cover rotated 90",
        &p,
        Ticks::SECOND,
        RenderQuality::Preview,
        &provider,
    );
    Command::SetRotate {
        indices: vec![0],
        rotate: Quarter::Cw270,
    }
    .apply(&mut p)
    .unwrap();
    assert_same(
        "cover rotated 270",
        &p,
        Ticks::SECOND,
        RenderQuality::Preview,
        &provider,
    );
    Command::SetRotate {
        indices: vec![0],
        rotate: Quarter::Cw180,
    }
    .apply(&mut p)
    .unwrap();
    Command::SetFit {
        indices: vec![0],
        fit: Fit::Contain,
    }
    .apply(&mut p)
    .unwrap();
    assert_same(
        "contain rotated 180",
        &p,
        Ticks::SECOND,
        RenderQuality::Preview,
        &provider,
    );
    p.settings.aspect = Aspect::Portrait9x16;
    assert_same(
        "portrait project",
        &p,
        Ticks::SECOND,
        RenderQuality::Preview,
        &provider,
    );
    assert_same(
        "full hd",
        &p,
        Ticks::SECOND,
        RenderQuality::Full(Resolution::FullHd),
        &provider,
    );
}

#[test]
fn ken_burns_matches_over_the_clip() {
    for motion in Motion::ALL {
        let (mut p, provider) = scene(TransitionKind::Cut);
        Command::SetMotion {
            indices: vec![0],
            motion,
        }
        .apply(&mut p)
        .unwrap();
        for ms in [0, 1_300, 2_700, 3_900] {
            assert_same(
                &format!("{motion:?} at {ms} ms"),
                &p,
                Ticks::from_millis(ms),
                RenderQuality::Preview,
                &provider,
            );
        }
    }
}

fn transforms() -> Vec<(&'static str, clipforge_core::Transform)> {
    use clipforge_core::Transform;
    let crop = Crop {
        left: 1_000,
        top: 0,
        right: 0,
        bottom: 2_000,
    };
    let zoom = Transform {
        zoom: 18_000,
        ..Transform::IDENTITY
    };
    let offset = Transform {
        x: 1_500,
        y: -800,
        ..Transform::IDENTITY
    };
    let angle = Transform {
        angle: 3_000,
        ..Transform::IDENTITY
    };
    let cropped = Transform {
        crop,
        ..Transform::IDENTITY
    };
    let all = Transform {
        zoom: 18_000,
        x: 1_500,
        y: -800,
        angle: 3_000,
        crop,
    };
    vec![
        ("zoom", zoom),
        ("offset", offset),
        ("angle", angle),
        ("crop", cropped),
        ("all", all),
    ]
}

fn set_transform(p: &mut Project, t: clipforge_core::Transform) {
    Command::SetTransform {
        entries: vec![(0, t)],
    }
    .apply(p)
    .unwrap();
}

/// Turned edges are aliased on the CPU and anti-aliased-free on the GPU too,
/// but sample positions differ by sub-pixels: the shared tolerance (mean < 3,
/// under 2 % of pixels off by more than 24) bounds the edge pixels.
#[test]
fn transformed_stills_match() {
    for fit in [Fit::Contain, Fit::Cover] {
        for (name, t) in transforms() {
            for rotate in [Quarter::None, Quarter::Cw90] {
                if rotate != Quarter::None && name != "all" {
                    continue;
                }
                let (mut p, provider) = scene(TransitionKind::Cut);
                Command::SetFit {
                    indices: vec![0, 1],
                    fit,
                }
                .apply(&mut p)
                .unwrap();
                Command::SetRotate {
                    indices: vec![0],
                    rotate,
                }
                .apply(&mut p)
                .unwrap();
                set_transform(&mut p, t);
                assert_same(
                    &format!("{fit:?} {name} {rotate:?}"),
                    &p,
                    Ticks::SECOND,
                    RenderQuality::Preview,
                    &provider,
                );
            }
        }
    }
}

#[test]
fn transformed_ken_burns_matches_over_the_clip() {
    let (_, all) = transforms().pop().unwrap();
    for motion in [Motion::ZoomIn, Motion::PanLeft] {
        let (mut p, provider) = scene(TransitionKind::Cut);
        Command::SetMotion {
            indices: vec![0],
            motion,
        }
        .apply(&mut p)
        .unwrap();
        set_transform(&mut p, all);
        for ms in [0, 2_000, 3_999] {
            assert_same(
                &format!("{motion:?} at {ms} ms"),
                &p,
                Ticks::from_millis(ms),
                RenderQuality::Preview,
                &provider,
            );
        }
    }
}

#[test]
fn untransformed_frames_are_unchanged() {
    let Some(g) = gpu() else { return };
    let (p, provider) = scene(TransitionKind::Cut);
    let mut q = p.clone();
    set_transform(&mut q, clipforge_core::Transform::IDENTITY);
    let a = g.render(&p, Ticks::SECOND, RenderQuality::Preview, &provider);
    let b = g.render(&q, Ticks::SECOND, RenderQuality::Preview, &provider);
    assert_eq!(a.rgba, b.rgba);
}

#[test]
fn every_transition_matches_through_the_overlap() {
    for kind in TransitionKind::ALL {
        let (p, provider) = scene(kind);
        // Overlap is 3.0 .. 4.0 s.
        for ms in [3_000, 3_250, 3_500, 3_750] {
            assert_same(
                &format!("{kind:?} at {ms} ms"),
                &p,
                Ticks::from_millis(ms),
                RenderQuality::Preview,
                &provider,
            );
        }
    }
}

#[test]
fn openings_placeholders_and_the_end_match() {
    for kind in [
        TransitionKind::FadeThroughWhite,
        TransitionKind::SlideLeft,
        TransitionKind::WipeUp,
        TransitionKind::Zoom,
    ] {
        let (mut p, provider) = scene(TransitionKind::Cut);
        Command::SetTransition {
            indices: vec![0],
            transition: Transition {
                kind,
                duration: Ticks::SECOND,
            },
        }
        .apply(&mut p)
        .unwrap();
        for ms in [0, 400, 800] {
            assert_same(
                &format!("opening {kind:?} at {ms} ms"),
                &p,
                Ticks::from_millis(ms),
                RenderQuality::Preview,
                &provider,
            );
        }
    }
    let (p, _) = scene(TransitionKind::CrossDissolve);
    let empty = MapProvider::default();
    assert_same(
        "placeholders in a dissolve",
        &p,
        Ticks::from_millis(3_500),
        RenderQuality::Preview,
        &empty,
    );
    assert_same(
        "beyond the end",
        &p,
        Ticks::from_seconds(60),
        RenderQuality::Preview,
        &empty,
    );
    assert_same(
        "empty project",
        &Project::new(),
        Ticks::ZERO,
        RenderQuality::Preview,
        &empty,
    );
}

/// Video frames change every call; the GPU must re-upload each new frame.
struct Ramp {
    id: MediaId,
}

impl SourceProvider for Ramp {
    fn still(&self, _: MediaId, _: u32) -> Option<SourceImage> {
        None
    }
    fn video_frame(&self, media: MediaId, t: Ticks, _: u32) -> Option<SourceImage> {
        (media == self.id).then(|| gradient(320, 180, (t.as_seconds_f64() * 40.0) as u8))
    }
}

#[test]
fn video_frames_are_uploaded_per_frame() {
    let id = MediaId::new();
    let mut p = Project::new();
    let mut clip = Clip::video(id, Ticks::from_seconds(10));
    clip.source = ClipSource::Video {
        in_point: Ticks::SECOND,
        out_point: Ticks::from_seconds(5),
    };
    Command::InsertClips {
        entries: vec![(0, clip)],
        media: vec![media(id, RefKind::Video)],
    }
    .apply(&mut p)
    .unwrap();
    let provider = Ramp { id };
    for s in [0, 1, 2, 3] {
        assert_same(
            &format!("video at {s} s"),
            &p,
            Ticks::from_seconds(s),
            RenderQuality::Preview,
            &provider,
        );
    }
}

/// Writes a frame as a binary PPM (for looking at captions by hand).
fn dump(name: &str, f: &Frame) {
    let Ok(dir) = std::env::var("CLIPFORGE_DUMP") else {
        return;
    };
    let mut out = format!("P6\n{} {}\n255\n", f.width, f.height).into_bytes();
    for px in f.rgba.as_chunks::<4>().0 {
        out.extend_from_slice(&px[..3]);
    }
    let _ = std::fs::write(std::path::Path::new(&dir).join(format!("{name}.ppm")), out);
}

#[test]
fn text_track_matches_through_its_animations() {
    use clipforge_core::project::TitleBackground;
    use clipforge_core::{TextAlign, TextItem, TextMotion};
    let (mut p, provider) = scene(TransitionKind::CrossDissolve);
    Command::InsertClips {
        entries: vec![(
            0,
            Clip::title(TitleBackground::Blue, Ticks::from_seconds(3)),
        )],
        media: vec![],
    }
    .apply(&mut p)
    .unwrap();
    // A title over the colour card, a boxed caption over the photos, and a
    // corner label; each with a different entrance.
    let mut title = TextItem::new(
        "Summer in Italy\nJuly 2024",
        Ticks::ZERO,
        Ticks::from_seconds(3),
    );
    title.style.font = "Playfair Display".into();
    title.style.points = 108;
    title.style.bold = true;
    title.enter.kind = TextMotion::Zoom;
    let mut caption = TextItem::new(
        "Rome, the Colosseum at dusk",
        Ticks::from_seconds(3),
        Ticks::from_seconds(5),
    );
    caption.y = 8_600;
    caption.style.background = Some([0, 0, 0, 150]);
    caption.style.font = "Montserrat".into();
    caption.enter.kind = TextMotion::SlideUp;
    caption.exit.kind = TextMotion::WipeRight;
    let mut label = TextItem::new("July 2024", Ticks::from_seconds(3), Ticks::from_seconds(8));
    label.x = 2_000;
    label.y = 1_200;
    label.width = 3_000;
    label.style.font = "Caveat".into();
    label.style.align = TextAlign::Left;
    label.style.italic = true;
    label.style.underline = true;
    label.style.color = [255, 220, 120, 255];
    label.enter.kind = TextMotion::WipeLeft;
    Command::InsertTexts {
        entries: vec![(0, title), (1, caption), (2, label)],
    }
    .apply(&mut p)
    .unwrap();
    for ms in [150, 1_500, 3_200, 4_000, 6_500, 7_800, 10_500] {
        for q in [
            RenderQuality::Preview,
            RenderQuality::Full(Resolution::FullHd),
        ] {
            assert_same(
                &format!("texts at {ms} ms"),
                &p,
                Ticks::from_millis(ms),
                q,
                &provider,
            );
        }
        dump(
            &format!("texts_{ms}"),
            &Compositor::new().render(
                &p,
                Ticks::from_millis(ms),
                RenderQuality::Preview,
                &provider,
            ),
        );
        if let Some(g) = gpu() {
            dump(
                &format!("texts_{ms}_gpu"),
                &g.render(
                    &p,
                    Ticks::from_millis(ms),
                    RenderQuality::Preview,
                    &provider,
                ),
            );
        }
    }
    // A text past the last clip still shows (over black).
    let tail = TextItem::new("The end", Ticks::from_seconds(10), Ticks::from_seconds(3));
    Command::InsertTexts {
        entries: vec![(3, tail)],
    }
    .apply(&mut p)
    .unwrap();
    assert_same(
        "text past the clips",
        &p,
        Ticks::from_millis(12_000),
        RenderQuality::Preview,
        &provider,
    );
}

/// Over the text's own pixels (where either renderer drew it), the share
/// off by more than 24 must stay small: a whole-frame mean would hide a
/// misplaced letter.
fn assert_text_same(label: &str, p: &Project, t: Ticks, sources: &dyn SourceProvider) {
    let Some(g) = gpu() else { return };
    let q = RenderQuality::Preview;
    let cpu = Compositor::new().render(p, t, q, sources);
    let gpu = g.render(p, t, q, sources);
    let mut bare = p.clone();
    bare.texts.clear();
    let base = Compositor::new().render(&bare, t, q, sources);
    let (mut text, mut bad) = (0u64, 0u64);
    let far = |a: &[u8; 4], b: &[u8; 4]| (0..3).map(|c| a[c].abs_diff(b[c])).max().unwrap_or(0);
    for ((c, g), b) in cpu
        .rgba
        .as_chunks::<4>()
        .0
        .iter()
        .zip(gpu.rgba.as_chunks::<4>().0)
        .zip(base.rgba.as_chunks::<4>().0)
    {
        if far(c, b) > 8 || far(g, b) > 8 {
            text += 1;
            if far(c, g) > 24 {
                bad += 1;
            }
        }
    }
    let share = if text == 0 {
        0.0
    } else {
        bad as f64 / text as f64
    };
    assert!(
        share < 0.04,
        "{label}: {:.2} % of {text} text pixels off",
        share * 100.0
    );
    let (mean, _) = diff(&cpu, &gpu);
    assert!(mean < 3.0, "{label}: mean diff {mean:.2}");
}

#[test]
fn new_text_animations_match_while_they_play() {
    use clipforge_core::{TextItem, TextMotion};
    let (mut p, provider) = scene(TransitionKind::Cut);
    let kinds = [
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
    for kind in kinds {
        // One text at a time, two lines with a box, entering over a second
        // and leaving over the last.
        let mut text = TextItem::new(
            "Summer in Italy\nJuly 2024",
            Ticks::ZERO,
            Ticks::from_seconds(4),
        );
        text.style.points = 90;
        text.style.background = Some([0, 0, 0, 140]);
        text.enter.kind = kind;
        text.enter.duration = Ticks::SECOND;
        text.exit.kind = kind;
        text.exit.duration = Ticks::SECOND;
        p.texts = vec![text];
        for ms in [80, 330, 500, 760, 2_000, 3_400] {
            assert_text_same(
                &format!("{kind:?} at {ms} ms"),
                &p,
                Ticks::from_millis(ms),
                &provider,
            );
        }
        if let Some(g) = gpu() {
            let t = Ticks::from_millis(330);
            let name = format!("{kind:?}").to_lowercase();
            dump(
                &format!("anim_{name}"),
                &Compositor::new().render(&p, t, RenderQuality::Preview, &provider),
            );
            dump(
                &format!("anim_{name}_gpu"),
                &g.render(&p, t, RenderQuality::Preview, &provider),
            );
        }
    }
}

/// Provider for the HDR test: a photo (SDR) and a video whose HLG frames
/// are a known ramp.
struct HdrSources {
    photo: MediaId,
    video: MediaId,
    map: MapProvider,
}

impl SourceProvider for HdrSources {
    fn still(&self, media: MediaId, max_edge: u32) -> Option<SourceImage> {
        self.map.still(media, max_edge)
    }

    fn video_frame(&self, media: MediaId, _: Ticks, max_edge: u32) -> Option<SourceImage> {
        self.map.still(media, max_edge)
    }

    fn video_frame_hlg(
        &self,
        media: MediaId,
        _: Ticks,
        _: u32,
    ) -> Option<clipforge_render::HlgImage> {
        if media != self.video {
            return None;
        }
        // Horizontal HLG ramp 0..1, 320 × 180.
        let (w, h) = (320u32, 180u32);
        let mut px = Vec::with_capacity((w * h * 4) as usize);
        for _ in 0..h {
            for x in 0..w {
                let v = (x * 65_535 / (w - 1)) as u16;
                px.extend_from_slice(&[v, v, v, u16::MAX]);
            }
        }
        Some(clipforge_render::HlgImage {
            width: w,
            height: h,
            rgba16: Arc::new(px),
        })
    }
}

#[test]
fn hdr_output_places_sdr_at_reference_white_and_keeps_hlg_video() {
    use clipforge_render::colour;
    let Some(g) = gpu() else { return };
    let (photo, video) = (MediaId::new(), MediaId::new());
    let mut map = MapProvider::default();
    // White on the left half, a grey ramp on the right (SDR photo).
    let (pw, ph) = (320u32, 180u32);
    let mut rgba = Vec::with_capacity((pw * ph * 4) as usize);
    for _ in 0..ph {
        for x in 0..pw {
            let v = if x < pw / 2 {
                255
            } else {
                ((x - pw / 2) * 255 / (pw / 2 - 1)) as u8
            };
            rgba.extend_from_slice(&[v, v, v, 255]);
        }
    }
    map.images.insert(
        photo,
        SourceImage {
            width: pw,
            height: ph,
            rgba: Arc::new(rgba),
        },
    );
    map.images.insert(video, gradient(320, 180, 0));
    let sources = HdrSources { photo, video, map };
    let mut p = Project::new();
    Command::InsertClips {
        entries: vec![
            (0, Clip::photo(sources.photo, Ticks::from_seconds(2))),
            (1, Clip::video(video, Ticks::from_seconds(2))),
        ],
        media: vec![media(photo, RefKind::Photo), media(video, RefKind::Video)],
    }
    .apply(&mut p)
    .unwrap();
    // The CPU compositor has no HDR path.
    assert!(
        Compositor::new()
            .render_hlg(&p, Ticks::SECOND, RenderQuality::Preview, &sources)
            .is_none()
    );

    let f = g
        .render_hlg(&p, Ticks::SECOND, RenderQuality::Preview, &sources)
        .unwrap();
    assert_eq!((f.width, f.height), (960, 540));
    let at = |f: &clipforge_render::Frame16, x: u32, y: u32| {
        let i = ((y * f.width + x) * 4) as usize;
        [f.rgba16[i], f.rgba16[i + 1], f.rgba16[i + 2]].map(|v| f32::from(v) / 65_535.0)
    };
    // SDR white → HLG 0.75 (BT.2408 reference white).
    let white = at(&f, 200, 270);
    assert!(white.iter().all(|c| (c - 0.75).abs() < 0.01), "{white:?}");
    // The shader's conversion matches the CPU maths along the SDR ramp.
    for x in (500..940).step_by(40) {
        let got = at(&f, x, 270);
        let src_x = (x as f32 / 960.0 * 320.0) as u32;
        let v = ((src_x - pw / 2) * 255 / (pw / 2 - 1)) as f32 / 255.0;
        let want = colour::sdr_to_hlg([v; 3]);
        assert!(
            (got[1] - want[1]).abs() < 0.02,
            "x {x}: {got:?} vs {want:?}"
        );
    }
    // The HLG video passes through: its ramp values arrive unchanged.
    let f = g
        .render_hlg(&p, Ticks::from_seconds(3), RenderQuality::Preview, &sources)
        .unwrap();
    for x in [100u32, 480, 860] {
        let got = at(&f, x, 270)[0];
        let want = x as f32 / 959.0;
        assert!((got - want).abs() < 0.01, "x {x}: {got} vs {want}");
    }
    // Title backgrounds and texts are SDR too: a white card → 0.75.
    Command::InsertClips {
        entries: vec![(
            2,
            Clip::title(
                clipforge_core::project::TitleBackground::White,
                Ticks::SECOND,
            ),
        )],
        media: vec![],
    }
    .apply(&mut p)
    .unwrap();
    let f = g
        .render_hlg(
            &p,
            Ticks::from_millis(4_500),
            RenderQuality::Preview,
            &sources,
        )
        .unwrap();
    let card = at(&f, 480, 270);
    let want = colour::sdr_to_hlg([244.0 / 255.0, 242.0 / 255.0, 238.0 / 255.0]);
    assert!(
        card.iter().zip(want).all(|(a, b)| (a - b).abs() < 0.01),
        "{card:?} vs {want:?}"
    );
}

/// Frames for any video: a solid colour per media.
struct AnyVideo;

impl SourceProvider for AnyVideo {
    fn still(&self, _: MediaId, _: u32) -> Option<SourceImage> {
        None
    }
    fn video_frame(&self, media: MediaId, _: Ticks, _: u32) -> Option<SourceImage> {
        let tint = (media.to_string().len() % 200) as u8;
        Some(gradient(320, 180, tint))
    }
}

/// Twelve videos, each a separate texture: the cache stays within its
/// budget (M8 memory ceilings) and the picture is still right.
#[test]
fn video_textures_stay_within_their_budget() {
    let Some(gpu) = gpu() else { return };
    let ids: Vec<MediaId> = (0..12).map(|_| MediaId::new()).collect();
    let mut p = Project::new();
    Command::InsertClips {
        entries: ids
            .iter()
            .enumerate()
            .map(|(i, id)| (i, Clip::video(*id, Ticks::SECOND)))
            .collect(),
        media: ids.iter().map(|id| media(*id, RefKind::Video)).collect(),
    }
    .apply(&mut p)
    .unwrap();
    // One 320 × 180 RGBA texture is 230 400 bytes; room for about three.
    let budget = 700_000;
    gpu.set_video_budget(budget);
    for i in 0..12 {
        let t = Ticks::from_millis(i * 1000 + 500);
        assert_same(
            &format!("video {i}"),
            &p,
            t,
            RenderQuality::Preview,
            &AnyVideo,
        );
        assert!(
            gpu.video_cache_bytes() <= budget,
            "{} > {budget} after clip {i}",
            gpu.video_cache_bytes()
        );
    }
    gpu.set_video_budget(512 * 1024 * 1024);
}

/// Collage pictures: a photo, a portrait photo turned by the library fix,
/// and a video; also plain photos with a crop area and "Fill frame".
struct CollageSources {
    map: MapProvider,
    video: MediaId,
}

impl SourceProvider for CollageSources {
    fn still(&self, media: MediaId, max_edge: u32) -> Option<SourceImage> {
        self.map.still(media, max_edge)
    }
    fn video_frame(&self, media: MediaId, t: Ticks, _: u32) -> Option<SourceImage> {
        (media == self.video).then(|| gradient(640, 360, (t.as_seconds_f64() * 40.0) as u8))
    }
}

#[test]
fn collages_match_in_every_layout_with_areas_rotation_and_video() {
    use clipforge_core::{Collage, CollageLayout, CollageSpacing, CropArea};
    let (a, b, v) = (MediaId::new(), MediaId::new(), MediaId::new());
    let mut map = MapProvider::default();
    map.images.insert(a, gradient(800, 600, 40));
    map.images.insert(b, gradient(600, 800, 200));
    let sources = CollageSources { map, video: v };
    let mut ma = media(a, RefKind::Photo);
    ma.crop = Some(CropArea {
        x: 5_000,
        y: 1_000,
        width: 4_000,
        height: 4_000,
    });
    let mut mb = media(b, RefKind::Photo);
    mb.rotate = Quarter::Cw90;
    mb.crop = Some(CropArea {
        x: 500,
        y: 4_000,
        width: 5_000,
        height: 5_000,
    });
    let mv = media(v, RefKind::Video);
    for layout in CollageLayout::ALL {
        let slots: Vec<MediaId> = [a, b, v]
            .iter()
            .copied()
            .cycle()
            .take(layout.slot_count())
            .collect();
        let collage = Collage {
            layout,
            slots,
            background: clipforge_core::project::TitleBackground::Blue,
            spacing: CollageSpacing::Wide,
            framing: Vec::new(),
        };
        let mut second = Clip::photo(a, Ticks::from_seconds(4));
        second.fit = Fit::Cover;
        second.transition_in = Transition {
            kind: TransitionKind::SlideLeft,
            duration: Ticks::SECOND,
        };
        let mut p = Project::new();
        Command::InsertClips {
            entries: vec![
                (0, Clip::collage(collage, Ticks::from_seconds(4))),
                (1, second),
            ],
            media: vec![ma.clone(), mb.clone(), mv.clone()],
        }
        .apply(&mut p)
        .unwrap();
        for ms in [500, 2_000, 3_500, 5_000] {
            assert_same(
                &format!("{layout:?} at {ms} ms"),
                &p,
                Ticks::from_millis(ms),
                RenderQuality::Preview,
                &sources,
            );
        }
    }
}

#[test]
fn framed_collage_cells_match() {
    use clipforge_core::collage::CellFraming;
    use clipforge_core::{Collage, CollageLayout, CollageSpacing, CropArea, Transform};
    let (a, b, v) = (MediaId::new(), MediaId::new(), MediaId::new());
    let mut map = MapProvider::default();
    map.images.insert(a, gradient(800, 600, 40));
    map.images.insert(b, gradient(600, 800, 200));
    let sources = CollageSources { map, video: v };
    let mut ma = media(a, RefKind::Photo);
    ma.crop = Some(CropArea {
        x: 5_000,
        y: 1_000,
        width: 4_000,
        height: 4_000,
    });
    let mut mb = media(b, RefKind::Photo);
    mb.rotate = Quarter::Cw90;
    let mv = media(v, RefKind::Video);
    let framings = [
        // Turned photo with a library turn on top (cell a, cropped).
        CellFraming {
            turn: Quarter::Cw90,
            ..CellFraming::PLAIN
        },
        // Transformed photo: zoomed in, moved, tilted, and turned.
        CellFraming {
            turn: Quarter::Cw180,
            transform: Transform {
                zoom: 16_000,
                x: 1_200,
                y: -900,
                angle: 2_000,
                ..Transform::IDENTITY
            },
        },
        // Zoomed out: the background shows around the video, turned.
        CellFraming {
            turn: Quarter::Cw270,
            ..CellFraming::PLAIN
        },
    ];
    for layout in [CollageLayout::TwoSideBySide, CollageLayout::ThreeColumns] {
        let slots: Vec<MediaId> = [a, b, v]
            .iter()
            .copied()
            .cycle()
            .take(layout.slot_count())
            .collect();
        let mut collage = Collage {
            layout,
            slots,
            background: clipforge_core::project::TitleBackground::Blue,
            spacing: CollageSpacing::Wide,
            framing: Vec::new(),
        };
        for (i, f) in framings.iter().take(collage.slots.len()).enumerate() {
            collage.set_framing(i, *f);
        }
        let mut p = Project::new();
        Command::InsertClips {
            entries: vec![(0, Clip::collage(collage, Ticks::from_seconds(4)))],
            media: vec![ma.clone(), mb.clone(), mv.clone()],
        }
        .apply(&mut p)
        .unwrap();
        for ms in [500, 2_000] {
            assert_same(
                &format!("framed {layout:?} at {ms} ms"),
                &p,
                Ticks::from_millis(ms),
                RenderQuality::Preview,
                &sources,
            );
        }
    }
}

/// More draws in one frame than the GPU's uniform ring holds (1024): the
/// ring is flushed and reused, so the texts drawn last (on top) still show.
#[test]
fn more_texts_than_uniform_slots_all_draw() {
    use clipforge_core::TextItem;
    let (mut p, provider) = scene(TransitionKind::Cut);
    let mut texts = Vec::new();
    for i in 0..1_100 {
        let mut t = TextItem::new("·", Ticks::ZERO, Ticks::from_seconds(4));
        t.x = 500 + (i % 40) * 225;
        t.y = 500 + (i / 40) * 320;
        t.width = 600;
        t.style.points = 24;
        t.lane = 1;
        texts.push((i as usize, t));
    }
    // Drawn last (lane 0 is on top): a large red box over most of the frame.
    let mut top = TextItem::new("AAAA\nBBBB", Ticks::ZERO, Ticks::from_seconds(4));
    top.width = 20_000;
    top.style.points = 400;
    top.style.background = Some([220, 30, 30, 255]);
    texts.push((texts.len(), top));
    Command::InsertTexts { entries: texts }
        .apply(&mut p)
        .unwrap();
    assert_same(
        "1100 texts",
        &p,
        Ticks::from_seconds(2),
        RenderQuality::Preview,
        &provider,
    );
}

/// Single stills with a crop area: fit inside, fill with a free area, with a
/// free transform on top, and with Ken Burns.
#[test]
fn crop_areas_match_for_single_stills() {
    use clipforge_core::CropArea;
    let area = CropArea {
        x: 1_500,
        y: 2_000,
        width: 6_000,
        height: 4_500,
    };
    let free = CropArea {
        x: 2_000,
        y: 3_000,
        width: 6_000,
        height: 3_000,
    };
    let cases: [(
        &str,
        Fit,
        CropArea,
        clipforge_core::Transform,
        Motion,
        Quarter,
    ); 6] = [
        (
            "inside",
            Fit::Contain,
            area,
            clipforge_core::Transform::IDENTITY,
            Motion::None,
            Quarter::None,
        ),
        (
            "fill free",
            Fit::Cover,
            free,
            clipforge_core::Transform::IDENTITY,
            Motion::None,
            Quarter::None,
        ),
        (
            "inside + transform",
            Fit::Contain,
            area,
            clipforge_core::Transform {
                zoom: 15_000,
                x: 800,
                angle: 900,
                ..clipforge_core::Transform::IDENTITY
            },
            Motion::None,
            Quarter::None,
        ),
        (
            "fill + zoom",
            Fit::Cover,
            free,
            clipforge_core::Transform {
                zoom: 20_000,
                ..clipforge_core::Transform::IDENTITY
            },
            Motion::None,
            Quarter::None,
        ),
        (
            "inside + ken burns",
            Fit::Contain,
            area,
            clipforge_core::Transform::IDENTITY,
            Motion::ZoomIn,
            Quarter::None,
        ),
        (
            "fill + pan + turn",
            Fit::Cover,
            free,
            clipforge_core::Transform::IDENTITY,
            Motion::PanLeft,
            Quarter::Cw90,
        ),
    ];
    for (name, fit, crop, transform, motion, rotate) in cases {
        for ms in [200, 1_000, 1_900] {
            let (mut p, provider) = scene(TransitionKind::Cut);
            if let Some(m) = p.media.get_mut(&p.clips[0].media) {
                m.crop = Some(crop);
            }
            Command::SetFit {
                indices: vec![0],
                fit,
            }
            .apply(&mut p)
            .unwrap();
            Command::SetRotate {
                indices: vec![0],
                rotate,
            }
            .apply(&mut p)
            .unwrap();
            p.clips[0].motion = motion;
            set_transform(&mut p, transform);
            assert_same(
                &format!("{name} at {ms} ms"),
                &p,
                Ticks::from_millis(ms),
                RenderQuality::Preview,
                &provider,
            );
        }
    }
}

/// A cleaned copy has the size of the original: a long-lived compositor must
/// still show its pixels once `cleaned` is set (and the originals when it is
/// cleared again).
#[test]
fn a_cleaned_copy_shows_on_the_same_gpu_compositor() {
    let Some(_) = gpu() else { return };
    let (mut p, mut provider) = scene(TransitionKind::Cut);
    let id = p.clips[0].media;
    let g = GpuCompositor::new().unwrap();
    let t = Ticks::SECOND;
    let before = g.render(&p, t, RenderQuality::Preview, &provider);
    let original = provider.images[&id].clone();
    provider.images.insert(id, gradient(800, 600, 220));
    let stale = g.render(&p, t, RenderQuality::Preview, &provider);
    assert_eq!(before, stale, "same picture path: served from the cache");
    p.media.get_mut(&id).unwrap().cleaned = Some("/cleaned.png".into());
    let after = g.render(&p, t, RenderQuality::Preview, &provider);
    assert_ne!(before, after, "the cleaned pixels show");
    p.media.get_mut(&id).unwrap().cleaned = None;
    provider.images.insert(id, original);
    assert_eq!(before, g.render(&p, t, RenderQuality::Preview, &provider));
}
