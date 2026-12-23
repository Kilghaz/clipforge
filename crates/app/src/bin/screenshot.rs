//! Renders the UI offscreen into PNGs for the visual pass in
//! `docs/ux/DESIGN.md` §5. No window, no OS screen-capture permission.
//!
//! ```text
//! cargo run -p clipforge-app --bin screenshot -- [scene ...] [--out DIR]
//! ```
//!
//! Scenes: `empty`, `populated`, the export window (`export` with Advanced
//! open, `export-running`, `export-done`, `export-small` scrolling),
//! `export-background` (toolbar progress), `settings`, `narrow` (900 × 560),
//! `collage` / `narrow-collage` (a selected collage), `crop` (the crop area
//! window, also `crop-free.png`), "Generate music" (`generate`, `generate-no-key`,
//! `generate-running`, `generate-result`, `generate-error`), `settings-key`
//! (an ElevenLabs key stored), `delete-folder` (the folder delete
//! confirmation), `transform` (transform mode with its handles),
//! `monitor-zoom` (transform mode at 25 % with a photo at 300 %),
//! `music-zoomed` (the music lane at the highest zoom: songs ~48,000 px wide)
//! and `gallery` (every component in every state, at 2× scale). Default is
//! all of them, written to `target/screenshots/<scene>.png`.

// Slint-generated code contains `unsafe`; the workspace-wide `deny` still
// applies to the hand-written code in this file.
#![allow(clippy::print_stdout, clippy::print_stderr)]

/// The app's own crop math, so the collage scene shows what the app computes.
#[allow(dead_code)]
#[path = "../editor_view/thumb.rs"]
mod thumb;

/// The app's tile renderer, so the texts scene shows real block pictures.
#[allow(dead_code)]
#[path = "../text_gallery/tiles.rs"]
mod tiles;

/// Generated Slint bindings; lints relaxed only for generated code.
mod ui {
    #![allow(
        // Generated with element debug info (debug builds) it contains
        // `todo!()` in paths the app never takes.
        clippy::todo,
        missing_debug_implementations,
        unreachable_pub,
        unused,
        clippy::all,
        clippy::pedantic,
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::todo,
        clippy::unimplemented,
        clippy::dbg_macro
    )]
    slint::include_modules!();
}

use std::path::{Path, PathBuf};
use std::rc::Rc;

use anyhow::{Context, Result, bail};
use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
use slint::platform::{Platform, PlatformError, WindowAdapter, WindowEvent};
use slint::{ComponentHandle, ModelRc, PhysicalSize, VecModel};
use slint::{Model, Rgb8Pixel};

use ui::{
    BlurryRow, Crumb, EditorState, ExportState, ExportWindow, FolderCell, GalleryWindow,
    GenerateMusicWindow, GenerateState, GeneratedTrack, GridRow, InspectorInfo, LibraryState,
    MainWindow, MediaCell, PreviewText, Shell, SongBlockView, SongItem, Strings, TagChip, TagView,
    TextBlockView, TimelineClip,
};

const SCENES: &[&str] = &[
    "empty",
    "populated",
    "export",
    "export-running",
    "export-done",
    "export-background",
    "settings",
    "settings-key",
    "generate",
    "generate-no-key",
    "generate-running",
    "generate-result",
    "generate-error",
    "narrow",
    "export-small",
    "export-hevc",
    "export-blurry",
    "library-download",
    "narrow-download",
    "recovered",
    "narrow-recovered",
    "library-rebuilt",
    "music",
    "music-zoomed",
    "missing",
    "title",
    "text",
    "text-edit",
    "timeline-gaps",
    "snapping",
    "library-folders",
    "projects",
    "about",
    "project-settings",
    "library-list",
    "collage",
    "narrow-collage",
    "collage-empty",
    "collage-cell-transform",
    "quit-export",
    "crop",
    "retouch-brushing",
    "retouch-running",
    "retouch-preview",
    "delete-folder",
    "gallery",
    "texts",
    "narrow-texts",
    "transform",
    "monitor-zoom",
];

/// A white picture whose alpha is a brushed stroke, as the window tints it.
fn brushed_overlay(w: u32, h: u32) -> slint::Image {
    let mut buf = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::new(w, h);
    let (x0, y0, x1, y1, r) = (
        w as f32 * 0.3,
        h as f32 * 0.35,
        w as f32 * 0.6,
        h as f32 * 0.5,
        h as f32 * 0.07,
    );
    for (i, px) in buf.make_mut_slice().iter_mut().enumerate() {
        let (x, y) = ((i as u32 % w) as f32, (i as u32 / w) as f32);
        let (dx, dy) = (x1 - x0, y1 - y0);
        let t = (((x - x0) * dx + (y - y0) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
        let d = ((x - (x0 + t * dx)).powi(2) + (y - (y0 + t * dy)).powi(2)).sqrt();
        *px = slint::Rgba8Pixel {
            r: 255,
            g: 255,
            b: 255,
            a: if d <= r { 255 } else { 0 },
        };
    }
    slint::Image::from_rgba8(buf)
}

struct Headless {
    window: Rc<MinimalSoftwareWindow>,
}

impl Platform for Headless {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
        Ok(self.window.clone())
    }
}

fn main() -> Result<()> {
    let mut scenes = Vec::new();
    let mut out = PathBuf::from("target/screenshots");
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        if a == "--out" {
            out = PathBuf::from(args.next().context("--out needs a directory")?);
        } else if SCENES.contains(&a.as_str()) {
            scenes.push(a);
        } else {
            bail!("unknown scene {a:?}; known: {}", SCENES.join(", "));
        }
    }
    if scenes.is_empty() {
        scenes = SCENES.iter().map(|s| (*s).to_owned()).collect();
    }
    std::fs::create_dir_all(&out)?;

    let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    slint::platform::set_platform(Box::new(Headless {
        window: window.clone(),
    }))
    .map_err(|e| anyhow::anyhow!("{e}"))?;

    let fixtures = fixtures_dir()?;
    for scene in scenes {
        let path = out.join(format!("{scene}.png"));
        if scene == "gallery" {
            // 2× so 1 px details (borders, centring) are visible.
            let (w, h, scale) = (1480, 7900, 2.0);
            window.dispatch_event(WindowEvent::ScaleFactorChanged {
                scale_factor: scale,
            });
            window.set_size(PhysicalSize::new(w * 2, h * 2));
            let gallery = GalleryWindow::new()?;
            gallery.set_sample(load(&fixtures, "photo_landscape.jpg")?);
            gallery.show()?;
            render(&window, w * 2, h * 2, &path)?;
            gallery.hide()?;
            window.dispatch_event(WindowEvent::ScaleFactorChanged { scale_factor: 1.0 });
            continue;
        }
        if scene == "projects" {
            let pw = ui::ProjectsWindow::new()?;
            pw.global::<Shell>().set_macos(false);
            let cover = load(&fixtures, "photo_landscape.jpg")?;
            let card =
                |title: &str, event: &str, clips: i32, len: &str, current: bool, has: bool| {
                    ui::ProjectCard {
                        title: title.into(),
                        event: event.into(),
                        clips,
                        length: len.into(),
                        edited: "2026-09-29".into(),
                        cover: cover.clone(),
                        has_cover: has,
                        current,
                    }
                };
            pw.set_cards(ModelRc::new(VecModel::from(vec![
                card("Italy 2026", "2026-07-12", 184, "12:40", true, true),
                card("Anna's birthday", "2026-03-02", 42, "3:05", false, true),
                card("", "", 0, "0:00", false, false),
                card(
                    "Alps hiking weekend with the whole family",
                    "2025-08-15",
                    96,
                    "7:20",
                    false,
                    true,
                ),
            ])));
            pw.set_selected(1);
            pw.show()?;
            let (w, h) = (760, 560);
            window.set_size(PhysicalSize::new(w, h));
            render(&window, w, h, &path)?;
            pw.hide()?;
            continue;
        }
        if scene == "project-settings" {
            let pw = ui::ProjectSettingsWindow::new()?;
            pw.global::<Shell>().set_macos(false);
            pw.set_project_name("Summer holiday".into());
            pw.set_event_text("2026-07-12".into());
            pw.set_event_suggested(true);
            pw.set_created_text("2026-09-20".into());
            pw.set_edited_text("2026-09-29".into());
            pw.show()?;
            let (w, h) = (440, 420);
            window.set_size(PhysicalSize::new(w, h));
            render(&window, w, h, &path)?;
            pw.hide()?;
            continue;
        }
        if scene == "crop" {
            // The crop area window on its own, at its natural size: the
            // frame shape (16:9 on the photo) and the free shape.
            let cw = ui::CropAreaWindow::new()?;
            cw.global::<Shell>().set_macos(false);
            let landscape = load(&fixtures, "photo_landscape.jpg")?;
            let size = landscape.size();
            // A 4:3 photo (the fixture is wider; the picture is only stretched).
            let _ = size;
            let aspect = 4.0_f32 / 3.0;
            cw.set_image(landscape);
            cw.set_has_image(true);
            cw.set_aspect(aspect);
            cw.set_had(true);
            cw.set_photo_name("IMG_4022.jpg".into());
            cw.set_frame_label("16:9".into());
            cw.show()?;
            let w = 760;
            for (free, file) in [
                (false, path.clone()),
                (true, path.with_file_name("crop-free.png")),
            ] {
                cw.set_frame_locked(!free);
                if free {
                    cw.set_crop_x(0.18);
                    cw.set_crop_y(0.12);
                    cw.set_crop_w(0.5);
                    cw.set_crop_h(0.7);
                    cw.set_cursor_grip(3);
                } else {
                    // The largest 16:9 rectangle, lower than the middle.
                    let h = (aspect / (16.0 / 9.0)).min(1.0);
                    cw.set_crop_x(0.0);
                    cw.set_crop_y((1.0 - h) * 0.6);
                    cw.set_crop_w(1.0);
                    cw.set_crop_h(h);
                    cw.set_cursor_grip(0);
                }
                window.set_size(PhysicalSize::new(w, 900));
                render(&window, w, 900, &file)?;
                // Again at the height the window opens with.
                #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                let h = cw.get_content_height().clamp(300.0, 900.0).ceil() as u32;
                window.set_size(PhysicalSize::new(w, h));
                render(&window, w, h, &file)?;
            }
            cw.hide()?;
            continue;
        }
        if scene.starts_with("retouch-") {
            // The Remove objects window on its own, sized to its content.
            let rw = ui::RetouchWindow::new()?;
            rw.set_image(load(&fixtures, "photo_landscape.jpg")?);
            rw.set_has_image(true);
            rw.set_aspect(1.5);
            rw.set_brush(0.05);
            match scene.as_str() {
                "retouch-brushing" => {
                    rw.set_overlay(brushed_overlay(480, 320));
                    rw.set_has_strokes(true);
                    rw.set_can_remove(true);
                }
                "retouch-running" => {
                    rw.set_overlay(brushed_overlay(480, 320));
                    rw.set_phase(1);
                    rw.set_progress(0.5);
                }
                _ => rw.set_phase(2),
            }
            rw.show()?;
            let w = 760;
            window.set_size(PhysicalSize::new(w, 900));
            render(&window, w, 900, &path)?;
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let h = rw.get_content_height().clamp(300.0, 900.0).ceil() as u32;
            window.set_size(PhysicalSize::new(w, h));
            render(&window, w, h, &path)?;
            rw.hide()?;
            continue;
        }
        if scene == "about" {
            let about = ui::AboutWindow::new()?;
            about.global::<Shell>().set_macos(false);
            about.set_app_version(env!("CARGO_PKG_VERSION").into());
            about.set_licences_available(true);
            about.show()?;
            let (w, h) = (420, 300);
            window.set_size(PhysicalSize::new(w, h));
            render(&window, w, h, &path)?;
            about.hide()?;
            continue;
        }
        if scene.starts_with("generate") {
            // The Generate music window on its own, sized to its content.
            let generate = GenerateMusicWindow::new()?;
            populate_generate(&generate, &scene);
            generate.show()?;
            let w = 520;
            window.set_size(PhysicalSize::new(w, 760));
            render(&window, w, 760, &path)?;
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let h = generate.get_content_height().clamp(320.0, 760.0) as u32;
            window.set_size(PhysicalSize::new(w, h));
            render(&window, w, h, &path)?;
            generate.hide()?;
            continue;
        }
        if scene == "settings" || scene == "settings-key" {
            // The settings window on its own, at its natural size.
            let settings = ui::SettingsWindow::new()?;
            settings.global::<Shell>().set_macos(false);
            settings.set_language_options(ModelRc::new(VecModel::from(vec![
                slint::SharedString::from("System language"),
                "English".into(),
                "Deutsch".into(),
            ])));
            settings.set_watched_folders(ModelRc::new(VecModel::from(vec![
                slint::SharedString::from("/Users/you/Pictures/Italy 2026"),
                "/Volumes/NAS/Family/Camera Uploads".into(),
            ])));
            if scene == "settings-key" {
                settings.set_elevenlabs_key_set(true);
                settings.set_elevenlabs_key_hint("••••3f9a".into());
            }
            settings.show()?;
            let (w, h) = (520, 760);
            window.set_size(PhysicalSize::new(w, h));
            render(&window, w, h, &path)?;
            settings.hide()?;
            continue;
        }
        if EXPORT_SCENES.contains(&scene.as_str()) {
            // The export window on its own, sized to its content as the
            // app does (320..760 px); `export-small` shows the scrolling.
            let export = ExportWindow::new()?;
            populate_export(&export, &scene);
            export.show()?;
            let w = 520;
            window.set_size(PhysicalSize::new(w, 760));
            render(&window, w, 760, &path)?;
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let content = export.get_content_height().clamp(320.0, 760.0) as u32;
            let h = if scene == "export-small" {
                420
            } else if scene == "export-blurry" {
                // The window grows to the dialog's minimum height.
                content.max(460)
            } else {
                content
            };
            window.set_size(PhysicalSize::new(w, h));
            render(&window, w, h, &path)?;
            export.hide()?;
            continue;
        }
        let (w, h) = if scene.starts_with("narrow") {
            (900, 560)
        } else {
            (1400, 860)
        };
        window.set_size(PhysicalSize::new(w, h));
        let app = MainWindow::new()?;
        populate(&app, &scene, &fixtures)?;
        app.show()?;
        render(&window, w, h, &path)?;
        app.hide()?;
    }
    Ok(())
}

/// Draws a few frames (layout first, then bindings that depend on layout
/// such as grid width and strip geometry) and writes the PNG.
const EXPORT_SCENES: &[&str] = &[
    "export",
    "export-running",
    "export-done",
    "export-small",
    "export-hevc",
    "export-blurry",
];

fn populate_export(export: &ExportWindow, scene: &str) {
    export.global::<Shell>().set_macos(false);
    let s = export.global::<ExportState>();
    s.set_export_size_text("153 MB".into());
    s.set_export_codec_name("HEVC".into());
    s.set_export_video_mbps(8.0);
    s.set_export_auto_video_mbps(8.0);
    s.set_export_hdr_availability(0);
    s.set_export_hdr(true);
    match scene {
        "export" | "export-small" => s.set_export_advanced_open(true),
        // Windows without the HEVC extension: the Store hint.
        "export-hevc" => s.set_export_hevc_hint(true),
        // Photos that will look soft at this size (#30).
        "export-blurry" => {
            let row = |name: &str, level: i32, score: i32| BlurryRow {
                name: name.into(),
                level,
                score,
            };
            s.set_blurry_rows(slint::ModelRc::new(slint::VecModel::from(vec![
                row("IMG_0412.jpg", 2, 18),
                row("Collage", 1, 41),
                row(
                    "A very long file name from the holiday in the mountains 2019.jpg",
                    1,
                    34,
                ),
            ])));
            s.set_blurry_open(true);
        }
        "export-running" => {
            s.set_export_status(1);
            s.set_export_progress(0.42);
            s.set_export_minutes_left(3);
        }
        _ => {
            s.set_export_status(2);
            s.set_export_output_name("Summer in Italy.mp4".into());
        }
    }
}

fn populate_generate(generate: &GenerateMusicWindow, scene: &str) {
    generate.global::<Shell>().set_macos(false);
    let s = generate.global::<GenerateState>();
    s.set_has_key(scene != "generate-no-key");
    s.set_track_count(3);
    s.set_each_text("4:00".into());
    s.set_total_text("12:00".into());
    if scene != "generate-no-key" {
        s.set_description("Warm acoustic guitar, gentle, summer evening".into());
        s.set_can_generate(true);
    }
    match scene {
        "generate-running" => {
            s.set_status(1);
            s.set_progress(0.42);
            s.set_current_track(2);
        }
        "generate-result" => {
            s.set_status(2);
            let track = |n: u32, playing| GeneratedTrack {
                title: format!("Warm acoustic guitar gentle summer evening 3f2a9c1d {n}").into(),
                duration_text: "4:00".into(),
                playing,
            };
            s.set_tracks(ModelRc::new(VecModel::from(vec![
                track(1, true),
                track(2, false),
                track(3, false),
            ])));
        }
        "generate-error" => {
            s.set_status(3);
            s.set_error(6);
            s.set_suggestion(
                "Warm acoustic guitar with soft percussion, relaxed summer mood".into(),
            );
        }
        _ => {}
    }
}

fn render(window: &Rc<MinimalSoftwareWindow>, w: u32, h: u32, path: &Path) -> Result<()> {
    let mut pixels = vec![Rgb8Pixel::default(); (w * h) as usize];
    for frame in 0..3 {
        slint::platform::update_timers_and_animations();
        window.draw_if_needed(|renderer| {
            renderer.render(&mut pixels, w as usize);
        });
        if frame == 0 {
            // Let panel animations (sections opening, fades) finish, so the
            // picture shows the settled state the user sees.
            std::thread::sleep(std::time::Duration::from_millis(300));
        }
    }
    // Draw the settled frame even if nothing asked for a redraw.
    window.request_redraw();
    slint::platform::update_timers_and_animations();
    window.draw_if_needed(|renderer| {
        renderer.render(&mut pixels, w as usize);
    });
    save_png(path, w, h, &pixels)?;
    println!("{}", path.display());
    Ok(())
}

fn fixtures_dir() -> Result<PathBuf> {
    let here = Path::new(env!("CARGO_MANIFEST_DIR"));
    let dir = here.join("../../fixtures");
    if !dir.is_dir() {
        bail!("fixtures directory not found at {}", dir.display());
    }
    Ok(dir)
}

fn load(fixtures: &Path, name: &str) -> Result<slint::Image> {
    slint::Image::load_from_path(&fixtures.join(name))
        .map_err(|e| anyhow::anyhow!("cannot load {name}: {e:?}"))
}

fn populate(app: &MainWindow, scene: &str, fixtures: &Path) -> Result<()> {
    app.global::<Shell>().set_macos(false);
    let editor = app.global::<EditorState>();
    editor.set_project_title("Summer holiday".into());
    editor.set_time_text("00:00:00".into());
    editor.set_total_text("00:00:00".into());

    if scene == "empty" {
        return Ok(());
    }

    let landscape = load(fixtures, "photo_landscape.jpg")?;
    let portrait = load(fixtures, "photo_portrait.png")?;
    let library = app.global::<LibraryState>();
    let mut rows = Vec::new();
    let mut index = 0;
    for r in 0..4 {
        let mut cells = Vec::new();
        for c in 0..3 {
            let kind = match (r + c) % 5 {
                0..=2 => 0,
                3 => 1,
                _ => 2,
            };
            let has_image = kind != 2 && (r + c) % 7 != 6;
            cells.push(MediaCell {
                index,
                id: format!("id-{index}").into(),
                title: match kind {
                    0 => format!("IMG_{:04}.jpg", 4021 + index),
                    1 => format!("Clip {}.mov", index),
                    _ => "Soundtrack.m4a".to_owned(),
                }
                .into(),
                subtitle: match kind {
                    0 => "12 Jul 2026".into(),
                    1 => "0:14 · 4K".into(),
                    _ => "3:42".into(),
                },
                image: if c % 2 == 0 {
                    landscape.clone()
                } else {
                    portrait.clone()
                },
                has_image,
                kind,
                cloud: index == 5,
                failed: index == 10,
                pending: index == 11,
                selected: index == 1 || index == 4,
                focused: false,
                cleaned: kind == 0 && index % 6 == 1,
                sharpness: if kind == 0 {
                    [0, 1, 2][(index % 3) as usize]
                } else {
                    -1
                },
                sharpness_score: if kind == 0 {
                    [82, 41, 18][(index % 3) as usize]
                } else {
                    0
                },
                ..Default::default()
            });
            index += 1;
        }
        rows.push(GridRow {
            cells: ModelRc::new(VecModel::from(cells)),
            folders: ModelRc::default(),
        });
    }
    library.set_rows(ModelRc::new(VecModel::from(rows)));
    library.set_total_count(index);
    library.set_selected_count(2);
    library.set_status_kind(3);
    library.set_import_added(12);
    library.set_import_existing(3);
    library.set_inspector(InspectorInfo {
        visible: true,
        title: "IMG_4022.jpg".into(),
        kind: 0,
        dimensions: "6000 × 4000".into(),
        duration: "".into(),
        captured: "12 Jul 2026, 14:03".into(),
        codec: "".into(),
        size: "8.4 MB".into(),
        path: "/Users/you/Pictures/Summer/IMG_4022.jpg".into(),
        status_kind: 1,
        error: "".into(),
        hdr: true,
        cleaned: true,
        can_retouch: true,
        ..Default::default()
    });
    library.set_inspector_image(landscape.clone());
    library.set_inspector_has_image(true);

    let mut clips = Vec::new();
    let mut x = 8.0;
    for i in 0..6 {
        let is_video = i == 2 || i == 4;
        // The show opens with a colour card.
        let is_title = i == 0;
        let width = if is_video { 240.0 } else { 160.0 };
        clips.push(TimelineClip {
            index: i,
            id: format!("clip-{i}").into(),
            title: if is_video {
                format!("Clip {i}.mov").into()
            } else {
                format!("IMG_{:04}.jpg", 4021 + i).into()
            },
            thumb: if i % 2 == 0 {
                landscape.clone()
            } else {
                portrait.clone()
            },
            has_thumb: true,
            x: x as f32,
            width: width as f32,
            overlap: if i > 0 { 40.0 } else { 0.0 },
            // The title scene selects the opening card; the others a photo.
            selected: if scene == "title" { i == 0 } else { i == 1 },
            duration_text: if is_video {
                "0:06".into()
            } else {
                "4.0 s".into()
            },
            // Cut, dissolve, fade, slide left, zoom, wipe left: overlays of both kinds.
            transition: [0, 1, 2, 4, 12, 8][usize::try_from(i).unwrap_or(0)],
            is_video,
            muted: i == 4,
            moving: i == 1 || i == 3,
            focused: false,
            is_title,
            title_bg: slint::Color::from_rgb_u8(22, 44, 84),
            is_collage: false,
            cells: ModelRc::default(),
            collage_bg: slint::Color::default(),
            crop: Default::default(),
            // Photos show the traffic light (a mix); videos and cards none.
            sharpness: if is_video || is_title { -1 } else { i % 3 },
            sharpness_score: [82, 41, 18][usize::try_from(i % 3).unwrap_or(0)],
            missing: false,
            missing_path: slint::SharedString::default(),
        });
        x += width - 40.0 + 4.0;
    }
    editor.set_clips(ModelRc::new(VecModel::from(clips)));
    // Two songs, the playlist loops once; fade-out at the end.
    let songs = [
        ("Sunny road.mp3", 360.0, false),
        ("Evening.m4a", 250.0, false),
        ("Sunny road.mp3", x as f32 - 618.0, true),
    ];
    let mut sx = 0.0f32;
    let blocks: Vec<SongBlockView> = songs
        .iter()
        .enumerate()
        .map(|(i, (t, w, repeat))| {
            let b = SongBlockView {
                index: if *repeat {
                    -1
                } else {
                    i32::try_from(i).unwrap_or(0)
                },
                x: sx,
                width: *w,
                title: (*t).into(),
                repeat: *repeat,
                selected: false,
                lead: 0.0,
                missing: false,
                missing_path: slint::SharedString::default(),
            };
            sx += w;
            b
        })
        .collect();
    editor.set_song_blocks(ModelRc::new(VecModel::from(blocks)));
    editor.set_music_fades(ModelRc::new(VecModel::from(vec![ui::MusicFadeView {
        x: sx - 120.0,
        width: 120.0,
        rising: false,
    }])));
    editor.set_music_show_end_x(sx);
    editor.set_music_songs_end_x(610.0);
    editor.set_songs(ModelRc::new(VecModel::from(vec![
        SongItem {
            title: "Sunny road.mp3".into(),
            duration_text: "0:09".into(),
            missing: false,
            missing_path: slint::SharedString::default(),
        },
        SongItem {
            title: "Evening.m4a".into(),
            duration_text: "0:06".into(),
            missing: false,
            missing_path: slint::SharedString::default(),
        },
    ])));
    editor.set_music_length_text("0:15".into());
    editor.set_show_length_text("0:26".into());
    editor.set_can_fit_music(true);

    editor.set_clip_count(6);
    editor.set_selected_count(1);
    // The selected clip (index 1) is a photo with a dissolve and a zoom-in.
    editor.set_transition_index(1);
    editor.set_motion_index(1);
    // Feedback of the last bulk action, as after "Shuffle motion".
    let strings = app.global::<Strings>();
    strings.set_count(6);
    editor.set_status_text(strings.get_shuffled_motion());
    editor.set_strip_width(x as f32);
    editor.set_playhead_x(300.0);
    editor.set_time_text("00:00:07".into());
    editor.set_total_text("00:00:26".into());
    // The preview is rendered by the real compositor, so the text on it
    // and the overlay's boxes can be checked against each other.
    let editing = scene == "text-edit";
    let (preview, boxes) = render_preview(fixtures, editing)?;
    editor.set_preview(preview);
    editor.set_frame_aspect(16.0 / 9.0);
    let snapping = scene == "snapping";
    let text_selected = scene == "text" || editing || snapping;
    editor.set_preview_texts(ModelRc::new(VecModel::from(
        boxes
            .iter()
            .enumerate()
            .map(|(i, b)| PreviewText {
                index: i32::try_from(i).unwrap_or(0),
                x: b.0,
                y: b.1,
                width: b.2,
                height: b.3,
                selected: text_selected && i == 0,
            })
            .collect::<Vec<_>>(),
    )));
    editor.set_text_blocks(ModelRc::new(VecModel::from(vec![
        TextBlockView {
            index: 0,
            x: 8.0,
            // The snapping scene ends this text on the end of clip 1 (x 292).
            width: if snapping { 284.0 } else { 300.0 },
            row: 0,
            title: "Summer in Italy".into(),
            selected: text_selected,
            focused: false,
            drop_target: false,
        },
        TextBlockView {
            index: 1,
            x: 330.0,
            width: 360.0,
            row: 0,
            title: "Rome, the Colosseum".into(),
            selected: false,
            focused: false,
            drop_target: false,
        },
    ])));
    editor.set_text_rows(1);
    editor.set_can_undo(true);
    editor.set_snapping(true);
    if snapping {
        editor.set_snap_guide_x(292.0);
    }

    // The percent readout normally comes from Rust (`editor_view::monitor`).
    editor.on_monitor_percent(|z| format!("{} %", (z * 100.0).round() as i32).into());
    if scene.ends_with("texts") {
        populate_texts(app);
    }
    match scene {
        // Export running in the background: the toolbar status button.
        "export-background" => {
            editor.set_export_status(1);
            editor.set_export_progress(0.42);
            editor.set_export_minutes_left(3);
        }
        // Cloud files selected, a download running (status bar).
        // Organisation: inside a folder with subfolders, a tag filter, items
        // in the project and tagged, the inspector with a fixed date.
        "library-folders" | "library-list" => {
            let list = scene == "library-list";
            app.global::<Shell>()
                .set_library_width(if list { 720.0 } else { 440.0 });
            library.set_list_mode(list);
            library.set_crumbs(ModelRc::new(VecModel::from(vec![
                Crumb {
                    id: -1,
                    name: "".into(),
                },
                Crumb {
                    id: 1,
                    name: "Trips".into(),
                },
                Crumb {
                    id: 2,
                    name: "Italy 2026".into(),
                },
            ])));
            library.set_tags(ModelRc::new(VecModel::from(vec![
                TagView {
                    id: 1,
                    label: "Beach".into(),
                    color: 5,
                    count: 12,
                    filtering: false,
                    state: 0,
                },
                TagView {
                    id: 2,
                    label: "Family".into(),
                    color: 0,
                    count: 30,
                    filtering: !list,
                    state: 2,
                },
            ])));
            library.set_tag_filter_count(i32::from(!list));
            library.set_searching(!list);
            let folders = |n: usize| -> GridRow {
                GridRow {
                    cells: ModelRc::default(),
                    folders: ModelRc::new(VecModel::from(
                        [("Rome", 48), ("Florence", 31), ("Venice", 1)][..n]
                            .iter()
                            .enumerate()
                            .map(|(i, (name, count))| FolderCell {
                                id: 10 + i32::try_from(i).unwrap_or(0),
                                name: (*name).into(),
                                count: *count,
                            })
                            .collect::<Vec<_>>(),
                    )),
                }
            };
            let old: Vec<GridRow> = library.get_rows().iter().collect();
            let mut rows = Vec::new();
            let mut cells: Vec<MediaCell> = old
                .iter()
                .flat_map(|r| r.cells.iter().collect::<Vec<_>>())
                .collect();
            for (i, c) in cells.iter_mut().enumerate() {
                c.used = i % 3 == 0;
                c.date = "2026-07-12".into();
                c.size = "4.2 MB".into();
                if c.kind == 1 {
                    c.length = "0:14".into();
                }
                if i % 2 == 0 {
                    c.tag_colors = ModelRc::new(VecModel::from(vec![0, 5]));
                    c.tag_text = "Family, Beach".into();
                }
                c.missing = i == 8;
                if !list {
                    c.place = "Trips / Italy 2026".into();
                }
            }
            if list {
                for n in 0..3 {
                    rows.push(GridRow {
                        cells: ModelRc::default(),
                        folders: ModelRc::new(VecModel::from(vec![
                            folders(3).folders.row_data(n).unwrap_or_default(),
                        ])),
                    });
                }
                for c in cells {
                    rows.push(GridRow {
                        cells: ModelRc::new(VecModel::from(vec![c])),
                        folders: ModelRc::default(),
                    });
                }
            } else {
                // Searching (tag filter): no folder tiles, three columns.
                for chunk in cells.chunks(3) {
                    rows.push(GridRow {
                        cells: ModelRc::new(VecModel::from(chunk.to_vec())),
                        folders: ModelRc::default(),
                    });
                }
            }
            library.set_rows(ModelRc::new(VecModel::from(rows)));
            let mut insp = library.get_inspector();
            insp.captured_edited = true;
            insp.tags = ModelRc::new(VecModel::from(vec![
                TagChip {
                    id: 2,
                    label: "Family".into(),
                    color: 0,
                },
                TagChip {
                    id: 1,
                    label: "Beach".into(),
                    color: 5,
                },
            ]));
            library.set_inspector(insp);
        }
        "library-download" | "narrow-download" => {
            library.set_selected_cloud_count(2);
            library.set_status_kind(4);
            library.set_download_files_done(1);
            library.set_download_files_total(2);
            library.set_download_bytes_done("340 MB".into());
            library.set_download_bytes_total("1.2 GB".into());
            library.set_download_progress(0.28);
        }
        // Started after a crash: the recovery InfoBar.
        "library-rebuilt" => library.set_rebuilt_visible(true),
        "recovered" | "narrow-recovered" => {
            editor.set_recovered_visible(true);
            editor.set_recovered_work(true);
            editor.set_crash_report_available(true);
        }
        "text" | "text-edit" => {
            // Texts and clips are never selected together.
            deselect_clips(&editor);
            editor.set_text_selected_count(1);
            editor.set_text_content("Summer in Italy".into());
            editor.set_text_font("Playfair Display".into());
            editor.set_text_points(97);
            editor.set_text_bold(true);
            editor.set_text_color_index(0);
            editor.set_text_shadow(true);
            editor.set_text_duration(4.0);
            // A letter motion in, open in the inspector with the exit.
            #[allow(clippy::cast_possible_truncation, clippy::cast_possible_wrap)]
            editor
                .set_text_enter_index(clipforge_core::text::TextMotion::Typewriter.index() as i32);
            let sections = app.global::<ui::InspectorSections>();
            sections.set_enter(true);
            sections.set_exit(true);
            editor.set_text_enter_seconds(0.8);
            editor.set_text_exit_index(1);
            editor.set_text_exit_seconds(0.5);
            editor.set_guide_x(if scene == "text" { 0.5 } else { -1.0 });
            if editing {
                editor.set_editing_index(0);
                editor.set_editing_text("Summer in Italy".into());
                editor.set_editing_family("Playfair Display".into());
                editor.set_editing_size(0.09);
                editor.set_editing_color(slint::Color::from_rgb_u8(255, 255, 255));
                editor.set_editing_bold(true);
            }
        }
        // A gap before clip 3: it fades in from black; the clips after it
        // keep their places. Texts in two lanes.
        "timeline-gaps" => {
            let model = editor.get_clips();
            for i in 3..model.row_count() {
                if let Some(mut c) = model.row_data(i) {
                    c.x += 100.0;
                    model.set_row_data(i, c);
                }
            }
            if let Some(mut c) = model.row_data(3) {
                c.overlap = 30.0;
                model.set_row_data(3, c);
            }
            editor.set_strip_width(x as f32 + 100.0);
            editor.set_text_rows(2);
            deselect_clips(&editor);
            editor.set_text_selected_count(1);
            editor.set_text_blocks(ModelRc::new(VecModel::from(vec![
                TextBlockView {
                    index: 0,
                    x: 8.0,
                    width: 300.0,
                    row: 0,
                    title: "Summer in Italy".into(),
                    selected: false,
                    focused: false,
                    drop_target: false,
                },
                TextBlockView {
                    index: 1,
                    x: 200.0,
                    width: 360.0,
                    row: 1,
                    title: "Rome, the Colosseum".into(),
                    selected: true,
                    focused: false,
                    drop_target: false,
                },
            ])));
        }
        // #37: a song with a gap before it, two songs crossfading (the
        // second trimmed and selected), a song after a gap, and the looped
        // repeat of the arrangement up to the end of the show.
        "music" => {
            deselect_clips(&editor);
            editor.set_music_selected(true);
            editor.set_music_selected_count(1);
            editor.set_can_split_songs(true);
            editor.set_music_fade_out(3.0);
            let end = editor.get_music_show_end_x();
            let block =
                |index: i32, x: f32, width: f32, title: &str, selected: bool| SongBlockView {
                    index,
                    x,
                    width,
                    title: title.into(),
                    repeat: index < 0,
                    selected,
                    lead: if index == 1 { 60.0 } else { 0.0 },
                    // Waves.flac was moved (#43).
                    missing: index == 2,
                    missing_path: if index == 2 {
                        "D:\\Music\\Sea\\Waves.flac".into()
                    } else {
                        slint::SharedString::default()
                    },
                };
            editor.set_song_blocks(ModelRc::new(VecModel::from(vec![
                block(0, 40.0, 300.0, "Sunny road.mp3", false),
                block(1, 280.0, 200.0, "Evening.m4a", true),
                block(2, 560.0, 180.0, "Waves.flac", false),
                block(-1, 740.0, (end - 740.0).max(1.0), "Sunny road.mp3", false),
            ])));
            editor.set_music_crossfades(ModelRc::new(VecModel::from(vec![ui::CrossfadeView {
                x: 280.0,
                width: 60.0,
            }])));
            editor.set_music_songs_end_x(740.0);
            editor.set_songs(ModelRc::new(VecModel::from(vec![
                SongItem {
                    title: "Sunny road.mp3".into(),
                    duration_text: "0:07".into(),
                    missing: false,
                    missing_path: slint::SharedString::default(),
                },
                SongItem {
                    title: "Evening.m4a".into(),
                    duration_text: "0:05".into(),
                    missing: false,
                    missing_path: slint::SharedString::default(),
                },
                SongItem {
                    title: "Waves.flac".into(),
                    duration_text: "0:04".into(),
                    missing: true,
                    missing_path: "D:\\Music\\Sea\\Waves.flac".into(),
                },
            ])));
            editor.set_music_length_text("0:18".into());
        }
        // The music lane at the highest zoom (200 px/s): a 4-minute song
        // crossfading into the next for 100 s, past the end of the show and
        // fading out; only the part in view is drawn.
        "music-zoomed" => {
            deselect_clips(&editor);
            editor.set_music_selected(true);
            editor.set_music_selected_count(1);
            editor.set_pixels_per_second(200.0);
            let block = |index: i32, x: f32, width: f32, title: &str| SongBlockView {
                index,
                x,
                width,
                title: title.into(),
                repeat: false,
                selected: index == 0,
                lead: if index == 1 { 20_000.0 } else { 0.0 },
                missing: false,
                missing_path: slint::SharedString::default(),
            };
            editor.set_song_blocks(ModelRc::new(VecModel::from(vec![
                block(0, 40.0, 48_000.0, "Sunny road.mp3"),
                block(1, 28_040.0, 48_000.0, "Evening.m4a"),
            ])));
            editor.set_music_crossfades(ModelRc::new(VecModel::from(vec![ui::CrossfadeView {
                x: 28_040.0,
                width: 20_000.0,
            }])));
            let end = editor.get_music_show_end_x();
            editor.set_music_songs_end_x(76_040.0);
            editor.set_music_fades(ModelRc::new(VecModel::from(vec![ui::MusicFadeView {
                x: end - 600.0,
                width: 600.0,
                rising: false,
            }])));
        }
        // #27: one photo selected, Framing open, transform mode on with a
        // non-identity transform (zoom 130 %, angle 8°, right crop 10 %).
        "transform" | "monitor-zoom" => {
            let zoomed = scene == "monitor-zoom";
            if zoomed {
                editor.set_monitor_zoom(0.25);
            }
            app.global::<ui::InspectorSections>().set_framing(true);
            editor.set_has_photo_target(true);
            editor.set_transform_available(true);
            editor.set_transform_mode(true);
            editor.set_can_reset_transform(true);
            editor.set_transform_zoom_text(if zoomed { "300" } else { "130" }.into());
            editor.set_transform_angle_text("8".into());
            editor.set_transform_crop_right_text("10".into());
            // The overlay's geometry, as the view model computes it: the
            // picture's box turned 8° about its centre, in frame fractions.
            let aspect = f64::from(editor.get_frame_aspect());
            // 300 %: the photo is three times the frame, handles far outside it.
            let (hw, hh) = if zoomed {
                (1.5 * aspect, 1.5)
            } else {
                (0.62_f64, 0.46_f64)
            };
            let (sin, cos) = 8.0_f64.to_radians().sin_cos();
            let at = |dx: f64, dy: f64| {
                let (x, y) = (
                    0.5 * aspect + dx * cos - dy * sin,
                    0.5 + dx * sin + dy * cos,
                );
                ui::TransformPoint {
                    x: (x / aspect) as f32,
                    y: y as f32,
                }
            };
            let corners = [at(-hw, -hh), at(hw, -hh), at(hw, hh), at(-hw, hh)];
            let edges = [at(0.0, -hh), at(hw, 0.0), at(0.0, hh), at(-hw, 0.0)];
            editor.set_transform_view(ui::TransformView {
                corners: ModelRc::new(VecModel::from(corners.to_vec())),
                edges: ModelRc::new(VecModel::from(edges.to_vec())),
                knob: at(0.0, -hh - 0.06),
                centre: at(0.0, 0.0),
                angle: 8.0,
                guide_x: false,
                guide_y: false,
                cell_x: 0.0,
                cell_y: 0.0,
                cell_w: 1.0,
                cell_h: 1.0,
                cell_mode: false,
            });
        }
        "collage" | "narrow-collage" => populate_collage(app, fixtures, false)?,
        // #34: a collage cell in transform mode (second picture turned a
        // quarter and zoomed 130 % at 8°): the cell outline marks the cell.
        "collage-cell-transform" => {
            populate_collage(app, fixtures, true)?;
            cell_transform_overlay(app);
        }
        // Quitting while an export runs in the background.
        "quit-export" => {
            editor.set_export_status(1);
            editor.set_export_progress(0.42);
            editor.set_quit_confirm_open(true);
        }
        // Deleting a folder that holds items (#23).
        "delete-folder" => {
            library.set_confirm_delete_name("Italy 2026".into());
            library.set_confirm_delete_count(128);
            library.set_confirm_delete_folder(4);
        }
        "collage-empty" => {
            // A new empty collage, a library drag over its canvas.
            populate_collage(app, fixtures, false)?;
            let clips = editor.get_clips();
            if let Some(mut row) = clips.row_data(1) {
                row.cells = ModelRc::default();
                row.duration_text = "4.0 s".into();
                clips.set_row_data(1, row);
            }
            editor.set_collage_layouts(ModelRc::default());
            editor.set_collage_cells(ModelRc::default());
            editor.set_collage_limit_text("".into());
            editor.set_can_split_collage(true);
            editor.set_duration_seconds(4.0);
            editor.set_collage_drop_hover(true);
            // The empty collage renders only its black background.
            let mut black = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::new(16, 9);
            for px in black.make_mut_slice() {
                *px = slint::Rgba8Pixel {
                    r: 0,
                    g: 0,
                    b: 0,
                    a: 255,
                };
            }
            editor.set_preview(slint::Image::from_rgba8(black));
        }
        // #43: the selected photo's file was moved; the inspector says so.
        "missing" => {
            let model = editor.get_clips();
            for i in 0..model.row_count() {
                if let Some(mut c) = model.row_data(i) {
                    c.selected = i == 3;
                    if i == 3 {
                        c.missing = true;
                        c.missing_path =
                            "C:\\Users\\you\\OneDrive\\Pictures\\Italy 2026\\IMG_4024.jpg".into();
                    }
                    model.set_row_data(i, c);
                }
            }
            editor.set_missing_count(1);
            editor.set_missing_path(
                "C:\\Users\\you\\OneDrive\\Pictures\\Italy 2026\\IMG_4024.jpg".into(),
            );
        }
        "title" => {
            // The opening colour card is selected: background, duration.
            editor.set_only_title_target(true);
            editor.set_has_title_target(true);
            editor.set_has_photo_target(false);
            editor.set_title_background_index(2);
            editor.set_transition_index(0);
        }
        _ => {}
    }
    Ok(())
}

/// No clip selected (texts or the music are, which excludes clips).
fn deselect_clips(editor: &EditorState<'_>) {
    let clips = editor.get_clips();
    for i in 0..clips.row_count() {
        if let Some(mut c) = clips.row_data(i) {
            c.selected = false;
            clips.set_row_data(i, c);
        }
    }
    editor.set_selected_count(0);
}

/// A selected three-picture collage: timeline card, inspector section and a
/// preview rendered by the real compositor (the portrait has a focus).
/// The Texts tab: every block with its real picture, one tile caught in
/// the middle of its entrance (the hovered one plays), another selected,
/// one text selected on the timeline ("Apply to 1 text").
fn populate_texts(app: &MainWindow) {
    use clipforge_core::Ticks;
    use clipforge_core::text_preset::{PresetCategory, presets};
    app.global::<Shell>().set_library_tab(1);
    let state = app.global::<ui::TextGalleryState>();
    let labels = state.get_blocks();
    let renderer = clipforge_render::text::TextRenderer::with_system_fonts(false);
    let all = presets();
    let picture = |i: usize| {
        let p = &all[i];
        let sample = labels
            .row_data(i)
            .map(|l| l.sample.to_string())
            .unwrap_or_default();
        let mut item = p.text(&sample, Ticks::ZERO);
        item.duration = p.enter.duration + Ticks::from_millis(1200) + p.exit.duration;
        // As `text_gallery::preview_item`: small text at 96 pt.
        item.style.points = item.style.points.max(96);
        // Tile 1 mid-entrance, the others fully shown.
        let t = if i == 1 {
            p.enter.duration / 2
        } else {
            p.enter.duration + Ticks::from_millis(600)
        };
        let frame = tiles::render_tile(&renderer, &item, t);
        let buffer = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(
            &frame.rgba,
            frame.width,
            frame.height,
        );
        slint::Image::from_rgba8(buffer)
    };
    let groups: Vec<ui::TextBlockGroup> = PresetCategory::ALL
        .iter()
        .enumerate()
        .map(|(g, c)| {
            let tiles: Vec<ui::TextBlockTileData> = all
                .iter()
                .enumerate()
                .filter(|(_, p)| p.category == *c)
                .map(|(i, _)| ui::TextBlockTileData {
                    index: i32::try_from(i).unwrap_or(0),
                    image: picture(i),
                    has_image: true,
                })
                .collect();
            ui::TextBlockGroup {
                category: i32::try_from(g).unwrap_or(0),
                tiles: ModelRc::new(VecModel::from(tiles)),
            }
        })
        .collect();
    state.set_count(i32::try_from(all.len()).unwrap_or(0));
    state.set_groups(ModelRc::new(VecModel::from(groups)));
    state.set_selected(4);
    state.set_selected_texts(1);
}

fn populate_collage(app: &MainWindow, fixtures: &Path, cell_transform: bool) -> Result<()> {
    use clipforge_core::{Collage, CollageLayout, CollageSpacing};
    use ui::{CollageCellView, CollageLayoutView};
    let editor = app.global::<EditorState>();
    let landscape = load(fixtures, "photo_landscape.jpg")?;
    let portrait = load(fixtures, "photo_portrait.png")?;
    let square = load(fixtures, "photo_square.tif")?;
    let thumbs = [portrait, landscape, square];
    let aspect = 16.0_f64 / 9.0;
    let fractions = |layout: CollageLayout, spacing: CollageSpacing| {
        Collage::cell_rects(layout, spacing, 1000.0 * aspect, 1000.0)
            .into_iter()
            .map(|c| {
                #[allow(clippy::cast_possible_truncation)]
                CollageCellView {
                    x: (c.x / (1000.0 * aspect)) as f32,
                    y: (c.y / 1000.0) as f32,
                    width: (c.width / (1000.0 * aspect)) as f32,
                    height: (c.height / 1000.0) as f32,
                    ..Default::default()
                }
            })
            .collect::<Vec<_>>()
    };
    let names = ["IMG_4022.jpg", "IMG_4023.jpg", "Clip 4.mov"];
    // The portrait's crop area is off centre (as in the preview rendered below).
    let focuses = [
        Some(clipforge_core::CropArea {
            x: 1_500,
            y: 1_000,
            width: 7_000,
            height: 5_000,
        }),
        None,
        None,
    ];
    let frame = fractions(CollageLayout::ThreeBigLeft, CollageSpacing::Thin);
    let make_cells = |card_width: Option<f32>| -> Vec<CollageCellView> {
        frame
            .iter()
            .zip(thumbs.iter().zip(names).zip(focuses))
            .enumerate()
            .map(|(i, (c, ((t, n), focus)))| {
                let (w, h) = (f64::from(c.width), f64::from(c.height));
                let cell_aspect = match card_width {
                    Some(width) => thumb::card_cell_aspect(w, h, width),
                    None => thumb::frame_cell_aspect(w, h, aspect),
                };
                let size = t.size();
                // The landscape picture is turned a quarter in its cell (#34).
                let turn = if i == 1 {
                    clipforge_core::Quarter::Cw90
                } else {
                    clipforge_core::Quarter::None
                };
                let k = thumb::thumb_crop(
                    (size.width, size.height),
                    turn,
                    focus,
                    clipforge_core::Fit::Cover,
                    cell_aspect,
                );
                CollageCellView {
                    thumb: t.clone(),
                    has_thumb: true,
                    is_video: i == 2,
                    title: n.into(),
                    crop: ui::ThumbCrop {
                        x: k.x,
                        y: k.y,
                        width: k.width,
                        height: k.height,
                        clip_x: k.clip_x,
                        clip_y: k.clip_y,
                        clip_width: k.clip_width,
                        clip_height: k.clip_height,
                        angle: k.angle,
                    },
                    ..c.clone()
                }
            })
            .collect()
    };
    let cells = make_cells(None);
    // The timeline card of clip 1 becomes the collage, cropped at card shape.
    let clips = editor.get_clips();
    if let Some(mut row) = clips.row_data(1) {
        row.is_collage = true;
        row.moving = false;
        row.cells = ModelRc::new(VecModel::from(make_cells(Some(row.width))));
        row.collage_bg = slint::Color::from_rgb_u8(0, 0, 0);
        row.duration_text = "0:06".into();
        clips.set_row_data(1, row);
    }
    let layouts: Vec<CollageLayoutView> = CollageLayout::for_count(3)
        .into_iter()
        .map(|l| CollageLayoutView {
            cells: ModelRc::new(VecModel::from(fractions(l, CollageSpacing::None))),
            kind: i32::try_from(CollageLayout::ALL.iter().position(|k| *k == l).unwrap_or(0))
                .unwrap_or(0),
        })
        .collect();
    editor.set_has_collage_target(true);
    editor.set_collage_layouts(ModelRc::new(VecModel::from(layouts)));
    editor.set_collage_layout_index(1);
    editor.set_collage_cells(ModelRc::new(VecModel::from(cells)));
    editor.set_collage_bg(slint::Color::from_rgb_u8(0, 0, 0));
    editor.set_collage_spacing_index(1);
    editor.set_collage_background_index(0);
    editor.set_collage_limit_text("0:06".into());
    editor.set_can_split_collage(true);
    editor.set_only_title_target(true);
    editor.set_has_photo_target(false);
    editor.set_duration_seconds(6.0);
    editor.set_preview(render_collage(fixtures, cell_transform)?);
    editor.set_preview_texts(ModelRc::default());
    Ok(())
}

/// Transform mode on the second cell of the `populate_collage` collage: the
/// cell outline and handles on its picture (zoom 130 %, 8 degrees), in frame
/// fractions as the view model computes them.
fn cell_transform_overlay(app: &MainWindow) {
    use clipforge_core::{Collage, CollageLayout, CollageSpacing};
    let editor = app.global::<EditorState>();
    let aspect = f64::from(editor.get_frame_aspect());
    let (fw, fh) = (1000.0 * aspect, 1000.0);
    let cells = Collage::cell_rects(CollageLayout::ThreeBigLeft, CollageSpacing::Thin, fw, fh);
    let c = cells[1];
    let (cx, cy) = (c.x + c.width / 2.0, c.y + c.height / 2.0);
    // The picture, turned a quarter, covers the cell; zoom 130 % about the centre.
    let (hw, hh) = (c.width / 2.0 * 1.3, c.height / 2.0 * 1.3);
    let (sin, cos) = 8.0_f64.to_radians().sin_cos();
    let at = |dx: f64, dy: f64| ui::TransformPoint {
        x: ((cx + dx * cos - dy * sin) / fw) as f32,
        y: ((cy + dx * sin + dy * cos) / fh) as f32,
    };
    let corners = [at(-hw, -hh), at(hw, -hh), at(hw, hh), at(-hw, hh)];
    let edges = [at(0.0, -hh), at(hw, 0.0), at(0.0, hh), at(-hw, 0.0)];
    editor.set_transform_available(true);
    editor.set_transform_mode(true);
    editor.set_can_reset_transform(true);
    editor.set_transform_view(ui::TransformView {
        corners: ModelRc::new(VecModel::from(corners.to_vec())),
        edges: ModelRc::new(VecModel::from(edges.to_vec())),
        knob: at(0.0, -hh - 0.06 * fh),
        centre: at(0.0, 0.0),
        angle: 8.0,
        guide_x: false,
        guide_y: false,
        cell_x: (c.x / fw) as f32,
        cell_y: (c.y / fh) as f32,
        cell_w: (c.width / fw) as f32,
        cell_h: (c.height / fh) as f32,
        cell_mode: true,
    });
}

/// The collage of `populate_collage` rendered by the CPU compositor.
fn render_collage(fixtures: &Path, cell_transform: bool) -> Result<slint::Image> {
    use clipforge_core::{
        Clip, Collage, CollageLayout, CollageSpacing, Command, CropArea, MediaId, MediaRef,
        Project, RefKind, Ticks,
    };
    use clipforge_render::source::MapProvider;
    use clipforge_render::{Compositor, RenderQuality, SourceImage};
    let mut provider = MapProvider::default();
    let mut refs = Vec::new();
    for (name, focus) in [
        (
            "photo_portrait.png",
            Some(CropArea {
                x: 1_500,
                y: 1_000,
                width: 7_000,
                height: 5_000,
            }),
        ),
        ("photo_landscape.jpg", None),
        ("photo_square.tif", None),
    ] {
        let img = image::open(fixtures.join(name))?.to_rgba8();
        let (w, h) = img.dimensions();
        let id = MediaId::new();
        provider.images.insert(
            id,
            SourceImage {
                width: w,
                height: h,
                rgba: std::sync::Arc::new(img.into_raw()),
            },
        );
        refs.push(MediaRef {
            pixel_size: Some((w, h)),
            name: name.into(),
            crop: focus,
            ..MediaRef::new(id, RefKind::Photo, "/fixture")
        });
    }
    let collage = Collage {
        layout: CollageLayout::ThreeBigLeft,
        slots: refs.iter().map(|r| r.id).collect(),
        background: clipforge_core::project::TitleBackground::Black,
        spacing: CollageSpacing::Thin,
        // The landscape picture turned a quarter; with `cell_transform` also
        // zoomed 130 % and tilted 8 degrees (what the cell overlay shows).
        // Trailing plain cells are left out (the model wants it trimmed).
        framing: vec![
            clipforge_core::CellFraming::PLAIN,
            clipforge_core::CellFraming {
                turn: clipforge_core::Quarter::Cw90,
                transform: if cell_transform {
                    clipforge_core::Transform {
                        zoom: 13_000,
                        angle: 800,
                        ..clipforge_core::Transform::IDENTITY
                    }
                } else {
                    clipforge_core::Transform::IDENTITY
                },
            },
        ],
    };
    let mut project = Project::new();
    Command::InsertClips {
        entries: vec![(0, Clip::collage(collage, Ticks::from_seconds(6)))],
        media: refs,
    }
    .apply(&mut project)
    .map_err(|e| anyhow::anyhow!("{e}"))?;
    let frame =
        Compositor::new().render(&project, Ticks::SECOND, RenderQuality::Preview, &provider);
    let buffer = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(
        &frame.rgba,
        frame.width,
        frame.height,
    );
    Ok(slint::Image::from_rgba8(buffer))
}

fn save_png(path: &Path, w: u32, h: u32, pixels: &[Rgb8Pixel]) -> Result<()> {
    let mut bytes = Vec::with_capacity(pixels.len() * 3);
    for p in pixels {
        bytes.extend_from_slice(&[p.r, p.g, p.b]);
    }
    let img: image::RgbImage =
        image::ImageBuffer::from_raw(w, h, bytes).context("buffer size mismatch")?;
    img.save(path)
        .with_context(|| format!("writing {}", path.display()))
}

/// A text box as fractions of the picture: x, y, width, height.
type BoxFrac = (f32, f32, f32, f32);

/// Renders the preview frame of a small project (the landscape fixture with
/// two texts) and returns it with the texts' boxes as picture fractions.
/// `hide_first` leaves the first text out, as while it is edited in place.
fn render_preview(fixtures: &Path, hide_first: bool) -> Result<(slint::Image, Vec<BoxFrac>)> {
    use clipforge_core::{Clip, Command, MediaId, MediaRef, Project, RefKind, TextItem, Ticks};
    use clipforge_render::source::MapProvider;
    use clipforge_render::{Compositor, RenderQuality, SourceImage};
    let img = image::open(fixtures.join("photo_landscape.jpg"))?.to_rgba8();
    let (w, h) = img.dimensions();
    let id = MediaId::new();
    let mut provider = MapProvider::default();
    provider.images.insert(
        id,
        SourceImage {
            width: w,
            height: h,
            rgba: std::sync::Arc::new(img.into_raw()),
        },
    );
    let mut project = Project::new();
    let media = MediaRef {
        pixel_size: Some((w, h)),
        name: "photo_landscape.jpg".into(),
        ..MediaRef::new(id, RefKind::Photo, "/fixture")
    };
    Command::InsertClips {
        entries: vec![(0, Clip::photo(id, Ticks::from_seconds(8)))],
        media: vec![media],
    }
    .apply(&mut project)
    .map_err(|e| anyhow::anyhow!("{e}"))?;
    let mut title = TextItem::new("Summer in Italy", Ticks::ZERO, Ticks::from_seconds(8));
    title.y = 4_200;
    title.style.font = "Playfair Display".into();
    title.style.points = 97;
    title.style.bold = true;
    let mut label = TextItem::new("Rome, the Colosseum", Ticks::ZERO, Ticks::from_seconds(8));
    label.y = 8_700;
    label.width = 5_000;
    label.style.font = "Montserrat".into();
    label.style.points = 45;
    label.style.background = Some([0, 0, 0, 170]);
    label.style.shadow = false;
    let texts = vec![title, label];
    let measure = clipforge_render::text::TextRenderer::new();
    let frame_size = RenderQuality::Preview.frame_size(project.settings.aspect);
    #[allow(clippy::cast_possible_truncation)]
    let boxes = texts
        .iter()
        .map(|t| {
            let b = measure.hit_box(t, frame_size);
            let (fw, fh) = (f64::from(frame_size.0), f64::from(frame_size.1));
            (
                (b.x / fw) as f32,
                (b.y / fh) as f32,
                (b.width / fw) as f32,
                (b.height / fh) as f32,
            )
        })
        .collect();
    project.texts = texts;
    if hide_first {
        project.texts.remove(0);
    }
    let frame = Compositor::new().render(
        &project,
        Ticks::from_seconds(2),
        RenderQuality::Preview,
        &provider,
    );
    let buffer = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(
        &frame.rgba,
        frame.width,
        frame.height,
    );
    Ok((slint::Image::from_rgba8(buffer), boxes))
}
