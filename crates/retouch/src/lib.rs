//! Object removal around an inpainting model (ADR-0024).
//!
//! The model only sees a small square crop around the marked area; the
//! result is scaled back and blended in strictly inside the mask, so every
//! unmarked pixel of the photo stays bit-identical at full resolution.

#![forbid(unsafe_code)]

use std::path::{Path, PathBuf};

use clipforge_jobs::{JobContext, Progress};
use image::RgbaImage;
use image::imageops::{self, FilterType};

/// RGBA8, tightly packed, upright.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Picture {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// One byte per pixel: 0 keep, >0 remove.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mask {
    pub width: u32,
    pub height: u32,
    pub data: Vec<u8>,
}

#[derive(Debug, thiserror::Error)]
pub enum RetouchError {
    #[error("cancelled")]
    Cancelled,
    #[error("nothing is marked")]
    EmptyMask,
    #[error("the picture and the mask differ in size")]
    SizeMismatch,
    #[error("the object removal model is missing")]
    ModelMissing,
    #[error("the object removal model failed: {0}")]
    Model(String),
    #[error("could not write {path}: {message}")]
    Write { path: PathBuf, message: String },
}

impl From<clipforge_jobs::Cancelled> for RetouchError {
    fn from(_: clipforge_jobs::Cancelled) -> Self {
        RetouchError::Cancelled
    }
}

/// A model that fills the masked part of a square picture.
pub trait Inpainter: Send + Sync {
    /// Side length the model runs at (MI-GAN: 512).
    fn size(&self) -> u32;
    /// `image` and `mask` are `size()`x`size()`; returns the filled picture of the same size.
    fn inpaint(&self, image: &Picture, mask: &Mask) -> Result<Picture, RetouchError>;
}

/// Width of the inward feather at crop scale, in pixels.
const FEATHER: f32 = 4.0;
/// Smallest padding around the mask's bounding box, in pixels.
const MIN_PAD: u32 = 32;

fn to_image(p: &Picture) -> Option<RgbaImage> {
    RgbaImage::from_raw(p.width, p.height, p.rgba.clone())
}

fn from_image(i: RgbaImage) -> Picture {
    Picture {
        width: i.width(),
        height: i.height(),
        rgba: i.into_raw(),
    }
}

fn valid(p: &Picture) -> bool {
    u64::from(p.width) * u64::from(p.height) * 4 == p.rgba.len() as u64
}

/// Removes the masked area at full resolution: padded crop around the
/// mask's bounding box (padding = 50 % of the box's long side, at least
/// 32 px, clipped to the picture), scaled to `model.size()` (down or up),
/// inpainted, scaled back, blended with an inward feather of 4 px (at crop
/// scale) ONLY where mask > 0. Every pixel where mask == 0 is bit-identical
/// to `image`. Calls `ctx.check()` between steps and reports
/// `Progress::of(step, 4, "")`.
pub fn remove(
    image: &Picture,
    mask: &Mask,
    model: &dyn Inpainter,
    ctx: &JobContext,
) -> Result<Picture, RetouchError> {
    ctx.check()?;
    if image.width != mask.width
        || image.height != mask.height
        || !valid(image)
        || u64::from(mask.width) * u64::from(mask.height) != mask.data.len() as u64
    {
        return Err(RetouchError::SizeMismatch);
    }
    let (w, h) = (image.width, image.height);

    // Bounding box of the marked pixels (x1, y1 exclusive).
    let (mut x0, mut y0, mut x1, mut y1) = (w, h, 0, 0);
    for (i, &m) in mask.data.iter().enumerate() {
        if m > 0 {
            let (x, y) = (i as u32 % w, i as u32 / w);
            x0 = x0.min(x);
            y0 = y0.min(y);
            x1 = x1.max(x + 1);
            y1 = y1.max(y + 1);
        }
    }
    if x1 == 0 {
        return Err(RetouchError::EmptyMask);
    }
    let pad = ((x1 - x0).max(y1 - y0) / 2).max(MIN_PAD);
    let cx0 = x0.saturating_sub(pad);
    let cy0 = y0.saturating_sub(pad);
    let cx1 = x1.saturating_add(pad).min(w);
    let cy1 = y1.saturating_add(pad).min(h);
    let (cw, ch) = (cx1 - cx0, cy1 - cy0);
    let size = model.size();

    // Step 1: crop and scale to the model size.
    let full = to_image(image).ok_or(RetouchError::SizeMismatch)?;
    let crop = imageops::crop_imm(&full, cx0, cy0, cw, ch).to_image();
    let mut crop_mask = image::GrayImage::new(cw, ch);
    for y in 0..ch {
        for x in 0..cw {
            let m = mask.data[((cy0 + y) * w + cx0 + x) as usize];
            crop_mask.put_pixel(x, y, image::Luma([m]));
        }
    }
    let small = from_image(imageops::resize(&crop, size, size, FilterType::Triangle));
    let small_mask = Mask {
        width: size,
        height: size,
        data: imageops::resize(&crop_mask, size, size, FilterType::Nearest).into_raw(),
    };
    ctx.progress(Progress::of(1, 4, ""));
    ctx.check()?;

    // Step 2: the model.
    let filled = model.inpaint(&small, &small_mask)?;
    if filled.width != size || filled.height != size || !valid(&filled) {
        return Err(RetouchError::Model("wrong output size".into()));
    }
    ctx.progress(Progress::of(2, 4, ""));
    ctx.check()?;

    // Step 3: back to crop size.
    let filled = to_image(&filled).ok_or(RetouchError::SizeMismatch)?;
    let back = imageops::resize(&filled, cw, ch, FilterType::Triangle);
    ctx.progress(Progress::of(3, 4, ""));
    ctx.check()?;

    // Step 4: blend inside the mask with an inward feather.
    let dist = distance_to_unmasked(&crop_mask);
    let mut out = image.clone();
    for y in 0..ch {
        for x in 0..cw {
            let i = (y * cw + x) as usize;
            if crop_mask.as_raw()[i] == 0 {
                continue;
            }
            let alpha = (dist[i] / FEATHER).clamp(0.0, 1.0);
            let o = (((cy0 + y) * w + cx0 + x) * 4) as usize;
            let fill = back.get_pixel(x, y).0;
            for (dst, &f) in out.rgba[o..o + 4].iter_mut().zip(&fill) {
                let src = f32::from(*dst);
                *dst = (src + (f32::from(f) - src) * alpha)
                    .round()
                    .clamp(0.0, 255.0) as u8;
            }
        }
    }
    ctx.progress(Progress::of(4, 4, ""));
    Ok(out)
}

/// Chamfer distance of every pixel to the nearest pixel with mask 0
/// (0 for unmasked pixels). Without any unmasked pixel it is infinite.
fn distance_to_unmasked(mask: &image::GrayImage) -> Vec<f32> {
    let (w, h) = (mask.width() as usize, mask.height() as usize);
    let raw = mask.as_raw();
    let mut d: Vec<f32> = raw
        .iter()
        .map(|&m| if m == 0 { 0.0 } else { f32::INFINITY })
        .collect();
    let diag = std::f32::consts::SQRT_2;
    for y in 0..h {
        for x in 0..w {
            let i = y * w + x;
            let mut v = d[i];
            if x > 0 {
                v = v.min(d[i - 1] + 1.0);
            }
            if y > 0 {
                v = v.min(d[i - w] + 1.0);
                if x > 0 {
                    v = v.min(d[i - w - 1] + diag);
                }
                if x + 1 < w {
                    v = v.min(d[i - w + 1] + diag);
                }
            }
            d[i] = v;
        }
    }
    for y in (0..h).rev() {
        for x in (0..w).rev() {
            let i = y * w + x;
            let mut v = d[i];
            if x + 1 < w {
                v = v.min(d[i + 1] + 1.0);
            }
            if y + 1 < h {
                v = v.min(d[i + w] + 1.0);
                if x + 1 < w {
                    v = v.min(d[i + w + 1] + diag);
                }
                if x > 0 {
                    v = v.min(d[i + w - 1] + diag);
                }
            }
            d[i] = v;
        }
    }
    d
}

/// Writes a lossless 8-bit PNG into `dir` (created if missing) under a new
/// unique name `<16 hex>.png`, via `<name>.tmp-<pid>` + rename; nothing is
/// left behind on error. Returns the final path.
pub fn write_png(picture: &Picture, dir: &Path) -> Result<PathBuf, RetouchError> {
    use std::hash::{BuildHasher, Hasher};
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);

    let werr = |path: &Path, e: &dyn std::fmt::Display| RetouchError::Write {
        path: path.to_path_buf(),
        message: e.to_string(),
    };
    std::fs::create_dir_all(dir).map_err(|e| werr(dir, &e))?;
    let img = to_image(picture).ok_or_else(|| werr(dir, &"picture buffer has the wrong length"))?;

    let pid = std::process::id();
    for _ in 0..8 {
        let mut hasher = std::collections::hash_map::RandomState::new().build_hasher();
        hasher.write_u32(pid);
        hasher.write_u64(COUNTER.fetch_add(1, Ordering::Relaxed));
        if let Ok(t) = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH) {
            hasher.write_u128(t.as_nanos());
        }
        let name = format!("{:016x}.png", hasher.finish());
        let path = dir.join(&name);
        if path.exists() {
            continue;
        }
        let tmp = dir.join(format!("{name}.tmp-{pid}"));
        let result = img
            .save_with_format(&tmp, image::ImageFormat::Png)
            .map_err(|e| werr(&path, &e))
            .and_then(|()| std::fs::rename(&tmp, &path).map_err(|e| werr(&path, &e)));
        if let Err(e) = result {
            let _ = std::fs::remove_file(&tmp);
            return Err(e);
        }
        return Ok(path);
    }
    Err(werr(dir, &"no free file name"))
}

pub const MODEL_FILE: &str = "migan.onnx";

/// Finds the bundled model: `$CLIPFORGE_MODEL_DIR/MODEL_FILE`, `<exe dir>/models/`,
/// `<exe dir>/../Resources/models/`, `<exe dir>/../retouch-model/` (dev: exe in target/debug),
/// `<exe dir>/../../retouch-model/` (tests: exe in target/debug/deps). First existing wins.
#[must_use]
pub fn model_path() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let env = std::env::var_os("CLIPFORGE_MODEL_DIR").map(PathBuf::from);
    find_model(&exe, env.as_deref())
}

fn find_model(exe: &Path, env_dir: Option<&Path>) -> Option<PathBuf> {
    let dir = exe.parent()?;
    let mut dirs: Vec<PathBuf> = Vec::new();
    if let Some(e) = env_dir {
        dirs.push(e.to_path_buf());
    }
    dirs.push(dir.join("models"));
    dirs.push(dir.join("../Resources/models"));
    dirs.push(dir.join("../retouch-model"));
    dirs.push(dir.join("../../retouch-model"));
    dirs.into_iter()
        .map(|d| d.join(MODEL_FILE))
        .find(|p| p.is_file())
}

/// Loads the model. Stub until the runtime lands (ST-25): `ModelMissing`
/// when the file is absent, `Model("no runtime yet")` otherwise.
pub fn load_model(path: &Path) -> Result<Box<dyn Inpainter>, RetouchError> {
    if !path.is_file() {
        return Err(RetouchError::ModelMissing);
    }
    Err(RetouchError::Model("no runtime yet".into()))
}

pub mod testing {
    use super::{Inpainter, Mask, Picture, RetouchError};

    /// Deterministic stand-in: fills the masked pixels with the mean colour
    /// of the unmasked pixels of the input (opaque). `size()` = 64.
    #[derive(Clone, Copy, Debug, Default)]
    pub struct FlatInpainter;

    impl Inpainter for FlatInpainter {
        fn size(&self) -> u32 {
            64
        }

        fn inpaint(&self, image: &Picture, mask: &Mask) -> Result<Picture, RetouchError> {
            let mut sum = [0u64; 3];
            let mut n = 0u64;
            for (px, &m) in image.rgba.as_chunks::<4>().0.iter().zip(&mask.data) {
                if m == 0 {
                    for c in 0..3 {
                        sum[c] += u64::from(px[c]);
                    }
                    n += 1;
                }
            }
            let mean = sum.map(|s| s.checked_div(n).unwrap_or(0) as u8);
            let mut out = image.clone();
            for (px, &m) in out.rgba.as_chunks_mut::<4>().0.iter_mut().zip(&mask.data) {
                if m > 0 {
                    px[..3].copy_from_slice(&mean);
                    px[3] = 255;
                }
            }
            Ok(out)
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::testing::FlatInpainter;
    use super::*;
    use clipforge_jobs::{JobError, JobEvent, Priority, Scheduler};
    use std::sync::{Arc, Mutex};

    /// Runs `f` as a job body; returns its result and the progress reports.
    fn in_job<T: Send + 'static>(
        cancel: bool,
        f: impl FnOnce(&JobContext) -> T + Send + 'static,
    ) -> (T, Vec<Progress>) {
        let sched = Scheduler::new(0);
        let slot = Arc::new(Mutex::new(None));
        let s2 = Arc::clone(&slot);
        sched.submit(Priority::Soon, "retouch-test", move |ctx| {
            if cancel {
                ctx.token.cancel();
            }
            *s2.lock().unwrap() = Some(f(ctx));
            Ok::<(), JobError>(())
        });
        let ran = sched.run_one();
        assert!(ran);
        let progress = sched
            .events()
            .try_iter()
            .filter_map(|e| match e {
                JobEvent::Progress { progress, .. } => Some(progress),
                _ => None,
            })
            .collect();
        let value = slot.lock().unwrap().take();
        (value.expect("job body did not run"), progress)
    }

    fn gradient(w: u32, h: u32) -> Picture {
        let mut rgba = Vec::new();
        for y in 0..h {
            for x in 0..w {
                rgba.extend([
                    (x * 255 / w) as u8,
                    (y * 255 / h) as u8,
                    ((x + y) % 251) as u8,
                    255,
                ]);
            }
        }
        Picture {
            width: w,
            height: h,
            rgba,
        }
    }

    fn rect_mask(w: u32, h: u32, x0: u32, y0: u32, mw: u32, mh: u32) -> Mask {
        let mut data = vec![0u8; (w * h) as usize];
        for y in y0..y0 + mh {
            for x in x0..x0 + mw {
                data[(y * w + x) as usize] = 255;
            }
        }
        Mask {
            width: w,
            height: h,
            data,
        }
    }

    /// Asserts unmasked pixels are identical; returns how many masked pixels changed.
    fn check(before: &Picture, after: &Picture, mask: &Mask) -> (usize, usize) {
        assert_eq!((before.width, before.height), (after.width, after.height));
        let (mut changed, mut masked) = (0, 0);
        for (i, &m) in mask.data.iter().enumerate() {
            let (a, b) = (
                &before.rgba[i * 4..i * 4 + 4],
                &after.rgba[i * 4..i * 4 + 4],
            );
            if m == 0 {
                assert_eq!(a, b, "unmasked pixel {i} changed");
            } else {
                masked += 1;
                changed += usize::from(a != b);
            }
        }
        (changed, masked)
    }

    fn run(pic: &Picture, mask: &Mask) -> Result<Picture, RetouchError> {
        let (p, m) = (pic.clone(), mask.clone());
        in_job(false, move |ctx| remove(&p, &m, &FlatInpainter, ctx)).0
    }

    #[test]
    fn removes_in_the_middle() {
        let pic = gradient(300, 200);
        let mask = rect_mask(300, 200, 130, 85, 40, 30);
        let out = run(&pic, &mask).unwrap();
        let (changed, masked) = check(&pic, &out, &mask);
        assert!(changed > masked / 2, "{changed} of {masked}");
    }

    #[test]
    fn mask_in_the_corner() {
        let pic = gradient(300, 200);
        let mask = rect_mask(300, 200, 0, 0, 30, 30);
        let out = run(&pic, &mask).unwrap();
        let (changed, _) = check(&pic, &out, &mask);
        assert!(changed > 0);
    }

    #[test]
    fn mask_larger_than_the_model() {
        let pic = gradient(1000, 800);
        let mask = rect_mask(1000, 800, 150, 150, 700, 500);
        let out = run(&pic, &mask).unwrap();
        let (changed, masked) = check(&pic, &out, &mask);
        assert!(changed > masked / 2);
    }

    #[test]
    fn empty_mask_is_an_error() {
        let pic = gradient(50, 50);
        let mask = Mask {
            width: 50,
            height: 50,
            data: vec![0; 2500],
        };
        assert!(matches!(run(&pic, &mask), Err(RetouchError::EmptyMask)));
    }

    #[test]
    fn mask_size_must_match() {
        let pic = gradient(50, 50);
        let mask = rect_mask(40, 50, 1, 1, 5, 5);
        assert!(matches!(run(&pic, &mask), Err(RetouchError::SizeMismatch)));
    }

    #[test]
    fn cancelled_token_cancels() {
        let pic = gradient(100, 100);
        let mask = rect_mask(100, 100, 40, 40, 10, 10);
        let (r, _) = in_job(true, move |ctx| remove(&pic, &mask, &FlatInpainter, ctx));
        assert!(matches!(r, Err(RetouchError::Cancelled)));
    }

    #[test]
    fn reports_four_steps() {
        let pic = gradient(100, 100);
        let mask = rect_mask(100, 100, 40, 40, 10, 10);
        let (r, progress) = in_job(false, move |ctx| remove(&pic, &mask, &FlatInpainter, ctx));
        assert!(r.is_ok());
        let done: Vec<u64> = progress.iter().map(|p| p.done).collect();
        assert_eq!(done, [1, 2, 3, 4]);
        assert!(progress.iter().all(|p| p.total == Some(4)));
    }

    #[test]
    fn png_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let sub = dir.path().join("a/b");
        let pic = gradient(37, 21);
        let path = write_png(&pic, &sub).unwrap();
        let name = path.file_name().unwrap().to_str().unwrap();
        assert_eq!(name.len(), 20);
        assert!(
            name.ends_with(".png")
                && name[..16]
                    .bytes()
                    .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        );
        let back = image::open(&path).unwrap().to_rgba8();
        assert_eq!(back.into_raw(), pic.rgba);
        let leftovers: Vec<_> = std::fs::read_dir(&sub)
            .unwrap()
            .filter_map(Result::ok)
            .filter(|e| e.file_name().to_string_lossy().contains(".tmp-"))
            .collect();
        assert!(leftovers.is_empty());
        let second = write_png(&pic, &sub).unwrap();
        assert_ne!(path, second);
    }

    #[test]
    fn png_into_a_file_fails_cleanly() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("plain");
        std::fs::write(&file, b"x").unwrap();
        let err = write_png(&gradient(4, 4), &file).unwrap_err();
        assert!(matches!(err, RetouchError::Write { .. }));
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn model_lookup_order() {
        let root = tempfile::tempdir().unwrap();
        let exe = root.path().join("target/debug/deps/app");
        std::fs::create_dir_all(exe.parent().unwrap()).unwrap();
        let touch = |rel: &str| {
            let p = root.path().join(rel).join(MODEL_FILE);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, b"m").unwrap();
            p
        };
        let canon = |p: Option<PathBuf>| p.map(|p| p.canonicalize().unwrap());
        assert_eq!(find_model(&exe, None), None);
        let far = touch("target/retouch-model");
        assert_eq!(canon(find_model(&exe, None)), canon(Some(far.clone())));
        let res = touch("target/debug/Resources/models");
        assert_eq!(canon(find_model(&exe, None)), canon(Some(res)));
        let bundled = touch("target/debug/deps/models");
        assert_eq!(canon(find_model(&exe, None)), canon(Some(bundled)));
        let envd = touch("envdir");
        assert_eq!(find_model(&exe, Some(envd.parent().unwrap())), Some(envd));
        // Dev layout: exe directly in target/debug.
        let dev_exe = root.path().join("target/debug/app");
        assert_eq!(canon(find_model(&dev_exe, None)), canon(Some(far)));
    }

    #[test]
    fn load_model_missing() {
        let dir = tempfile::tempdir().unwrap();
        let r = load_model(&dir.path().join("nope.onnx"));
        assert!(matches!(r, Err(RetouchError::ModelMissing)));
        let f = dir.path().join(MODEL_FILE);
        std::fs::write(&f, b"x").unwrap();
        assert!(matches!(load_model(&f), Err(RetouchError::Model(_))));
    }
}
