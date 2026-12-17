//! Runs the real MI-GAN model. Skips when `cargo xtask model` was not run.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stderr
)]

use std::path::PathBuf;
use std::time::Instant;

use clipforge_jobs::{JobContext, JobError, Priority, Scheduler};
use clipforge_retouch::{Mask, Picture, load_model, model_path, remove};
use image::imageops::{self, FilterType};
use std::sync::{Arc, Mutex};

/// Runs `f` as a job body (a `JobContext` only exists inside a job).
fn in_job<T: Send + 'static>(f: impl FnOnce(&JobContext) -> T + Send + 'static) -> T {
    let sched = Scheduler::new(0);
    let slot = Arc::new(Mutex::new(None));
    let s2 = Arc::clone(&slot);
    sched.submit(Priority::Soon, "model-test", move |ctx| {
        *s2.lock().unwrap() = Some(f(ctx));
        Ok::<(), JobError>(())
    });
    assert!(sched.run_one());
    slot.lock().unwrap().take().expect("job body did not run")
}

fn fixture() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/photo_landscape.jpg")
}

fn picture(w: u32, h: u32) -> Picture {
    let img = image::open(fixture()).expect("fixture").to_rgba8();
    let img = imageops::resize(&img, w, h, FilterType::Triangle);
    Picture {
        width: w,
        height: h,
        rgba: img.into_raw(),
    }
}

fn ellipse(w: u32, h: u32, cx: f64, cy: f64, rx: f64, ry: f64) -> Mask {
    let mut data = vec![0u8; (w * h) as usize];
    for y in 0..h {
        for x in 0..w {
            let dx = (f64::from(x) - cx) / rx;
            let dy = (f64::from(y) - cy) / ry;
            if dx * dx + dy * dy <= 1.0 {
                data[(y * w + x) as usize] = 255;
            }
        }
    }
    Mask {
        width: w,
        height: h,
        data,
    }
}

#[test]
fn removes_an_area_and_keeps_every_other_pixel() {
    let Some(path) = model_path() else {
        eprintln!("skipped: no model (run `cargo xtask model`)");
        return;
    };
    let model = load_model(&path).expect("load model");
    assert_eq!(model.size(), 512);
    let (w, h) = (1200, 900);
    let pic = picture(w, h);
    let mask = ellipse(w, h, 600.0, 450.0, 120.0, 90.0);
    let (pic2, mask2) = (pic.clone(), mask.clone());
    let out = in_job(move |ctx| remove(&pic2, &mask2, model.as_ref(), ctx)).expect("remove");
    assert_eq!((out.width, out.height), (w, h));
    let mut changed = 0usize;
    for (i, m) in mask.data.iter().enumerate() {
        let (a, b) = (&pic.rgba[i * 4..i * 4 + 4], &out.rgba[i * 4..i * 4 + 4]);
        if *m == 0 {
            assert_eq!(a, b, "unmasked pixel {i} changed");
        } else if a != b {
            changed += 1;
        }
    }
    let masked = mask.data.iter().filter(|m| **m > 0).count();
    assert!(
        changed * 2 > masked,
        "only {changed} of {masked} masked pixels changed"
    );
}

#[test]
#[ignore = "benchmark: run with --run-ignored only --no-capture"]
fn bench_24mp() {
    let Some(path) = model_path() else {
        eprintln!("skipped: no model (run `cargo xtask model`)");
        return;
    };
    let (w, h) = (6000, 4000);
    let pic = picture(w, h);
    let mask = ellipse(w, h, 3000.0, 2000.0, 200.0, 150.0);
    let t = Instant::now();
    let model = load_model(&path).expect("load model");
    eprintln!("load: {:?}", t.elapsed());
    in_job(move |ctx| {
        let mut times = Vec::new();
        for i in 0..6 {
            let t = Instant::now();
            remove(&pic, &mask, model.as_ref(), ctx).expect("remove");
            let d = t.elapsed();
            if i == 0 {
                eprintln!("first run: {d:?}");
            } else {
                times.push(d);
            }
        }
        times.sort();
        eprintln!("median of 5: {:?}", times[2]);
    });
}
