//! UI timing against the PLAN.md §3.4 budgets, run by hand:
//! `cargo nextest run --release -p clipforge-app --test perf_ui --run-ignored all --no-capture`
//!
//! Uses Slint's software renderer (as the screenshot tool does), so the
//! numbers are an upper bound: the app draws with femtovg on the GPU.
//! Results go into `docs/perf.md`.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stderr,
    clippy::cast_precision_loss
)]

use std::rc::Rc;
use std::time::Instant;

use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
use slint::platform::{Platform, PlatformError, WindowAdapter, WindowEvent};
use slint::{ComponentHandle, LogicalPosition, Model, ModelRc, PhysicalSize, Rgb8Pixel, VecModel};

mod ui {
    #![allow(
        clippy::todo,
        unreachable_pub,
        clippy::all,
        clippy::pedantic,
        clippy::nursery,
        unused,
        missing_debug_implementations,
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic
    )]
    slint::include_modules!();
}
use ui::{EditorState, GridRow, LibraryState, MainWindow, MediaCell, TimelineClip};

struct Headless(Rc<MinimalSoftwareWindow>);
impl Platform for Headless {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
        Ok(self.0.clone())
    }
}

const W: u32 = 1400;
const H: u32 = 860;

fn setup() -> (Rc<MinimalSoftwareWindow>, MainWindow) {
    let window = MinimalSoftwareWindow::new(RepaintBufferType::ReusedBuffer);
    slint::platform::set_platform(Box::new(Headless(window.clone()))).unwrap();
    window.set_size(PhysicalSize::new(W, H));
    let app = MainWindow::new().unwrap();
    app.show().unwrap();
    (window, app)
}

/// Milliseconds for one update + redraw.
fn frame(window: &MinimalSoftwareWindow, pixels: &mut [Rgb8Pixel]) -> f64 {
    let start = Instant::now();
    slint::platform::update_timers_and_animations();
    window.draw_if_needed(|r| {
        r.render(pixels, W as usize);
    });
    start.elapsed().as_secs_f64() * 1000.0
}

fn clip(i: usize, selected: bool) -> TimelineClip {
    TimelineClip {
        index: i32::try_from(i).unwrap(),
        id: format!("c{i}").into(),
        title: format!("IMG_{i:04}.jpg").into(),
        // 1 000 clips zoomed out to ~30 px each: the software renderer used
        // here stores coordinates in 16 bits, so the strip must stay below
        // 32 767 px (the app's GPU renderer has no such limit).
        x: (i * 30) as f32,
        width: 28.0,
        overlap: if i.is_multiple_of(3) { 6.0 } else { 0.0 },
        selected,
        duration_text: "4.0 s".into(),
        transition: i32::try_from(i % 13).unwrap(),
        moving: i.is_multiple_of(2),
        ..TimelineClip::default()
    }
}

#[test]
#[ignore = "timing, run by hand"]
fn timeline_with_1000_clips_and_library_grid_with_20000_items() {
    let (window, app) = setup();
    let mut pixels = vec![Rgb8Pixel::default(); (W * H) as usize];
    let _ = frame(&window, &mut pixels);

    // Timeline: 1 000 clips, then a bulk change of every row (what a bulk
    // command does to the model) and a redraw.
    let e = app.global::<EditorState>();
    let model = Rc::new(VecModel::from(
        (0..1_000).map(|i| clip(i, false)).collect::<Vec<_>>(),
    ));
    let start = Instant::now();
    e.set_clips(ModelRc::from(model.clone()));
    e.set_clip_count(1_000);
    e.set_strip_width(30_000.0);
    let first = frame(&window, &mut pixels) + start.elapsed().as_secs_f64() * 1000.0;
    eprintln!(
        "{:<52} {first:8.2} ms",
        "timeline: show 1 000 clips (first frame)"
    );
    let mut worst = 0f64;
    for round in 0..5 {
        let start = Instant::now();
        for i in 0..model.row_count() {
            model.set_row_data(i, clip(i, round % 2 == 0));
        }
        let ms = start.elapsed().as_secs_f64() * 1000.0 + frame(&window, &mut pixels);
        worst = worst.max(ms);
    }
    eprintln!(
        "{:<52} {worst:8.2} ms (worst of 5)",
        "timeline: bulk change of 1 000 rows + redraw"
    );

    // Library: 20 000 items in rows of 3, then wheel scrolling over the grid.
    let l = app.global::<LibraryState>();
    let rows: Vec<GridRow> = (0..20_000 / 3)
        .map(|r| GridRow {
            cells: ModelRc::new(VecModel::from(
                (0..3)
                    .map(|c| MediaCell {
                        index: r * 3 + c,
                        title: format!("IMG_{:05}.jpg", r * 3 + c).into(),
                        subtitle: "12 Jul 2026".into(),
                        ..MediaCell::default()
                    })
                    .collect::<Vec<_>>(),
            )),
            folders: ModelRc::default(),
        })
        .collect();
    l.set_rows(ModelRc::new(VecModel::from(rows)));
    l.set_total_count(20_000);
    let _ = frame(&window, &mut pixels);
    let mut times = Vec::new();
    for _ in 0..120 {
        window
            .window()
            .dispatch_event(WindowEvent::PointerScrolled {
                position: LogicalPosition::new(180.0, 450.0),
                delta_x: 0.0,
                delta_y: -60.0,
            });
        times.push(frame(&window, &mut pixels));
    }
    times.sort_by(f64::total_cmp);
    let median = times[times.len() / 2];
    let p95 = times[times.len() * 95 / 100];
    eprintln!(
        "{:<52} {median:8.2} ms median, {p95:.2} ms p95",
        "library: scroll 20 000 items (per frame)"
    );
    eprintln!("budgets: bulk command + UI < 50 ms; grid scroll at 60 fps (< 16.7 ms per frame)");
    assert!(worst < 50.0, "timeline bulk update too slow");
    assert!(p95 < 16.7, "grid scrolling below 60 fps");
}
