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
    /// Only the RGB of the result is used; the alpha channel is ignored.
    fn inpaint(&self, image: &Picture, mask: &Mask) -> Result<Picture, RetouchError>;
}

/// Width of the inward feather at crop scale, in pixels.
const FEATHER: f32 = 4.0;
/// Smallest padding around the mask's bounding box, in pixels.
const MIN_PAD: usize = 32;

fn valid(p: &Picture) -> bool {
    u64::from(p.width) * u64::from(p.height) * 4 == p.rgba.len() as u64
}

/// Index into a mirrored extension of `0..n` (edge pixel not repeated).
fn reflect(i: usize, n: usize) -> usize {
    if n <= 1 {
        return 0;
    }
    let period = 2 * (n - 1);
    let m = i % period;
    if m >= n { period - m } else { m }
}

/// Grows every set pixel by `r` in both directions (square kernel).
fn dilate(data: &mut [u8], w: usize, h: usize, r: usize) {
    let mut tmp = vec![0u8; data.len()];
    for y in 0..h {
        for x in 0..w {
            if data[y * w + x] > 0 {
                for xx in x.saturating_sub(r)..=(x + r).min(w - 1) {
                    tmp[y * w + xx] = 255;
                }
            }
        }
    }
    data.fill(0);
    for y in 0..h {
        for x in 0..w {
            if tmp[y * w + x] > 0 {
                for yy in y.saturating_sub(r)..=(y + r).min(h - 1) {
                    data[yy * w + x] = 255;
                }
            }
        }
    }
}

/// Removes the masked area at full resolution. The crop is a square around
/// the mask's bounding box (side = bounding box plus a padding of 50 % of
/// its long side, at least 32 px, clipped to the picture, then grown to a
/// square and shifted to stay inside the picture; if the picture is too
/// small for a square the crop keeps its aspect ratio and is padded with
/// reflected pixels, mask 0, up to the model size). It is scaled to
/// `model.size()` (down or up), the mask is scaled by coverage (a model pixel
/// is masked if any source pixel under it is) and dilated by 2 model pixels,
/// the model fills it, the result is scaled back and blended with an inward
/// feather of 4 px (at crop scale) ONLY where mask > 0. Only the RGB of the
/// model output is used; the source alpha is kept. Every pixel where
/// mask == 0 is bit-identical to `image`. Calls `ctx.check()` between steps
/// and reports `Progress::of(step, 4, "")`.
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
    let (w, h) = (image.width as usize, image.height as usize);

    // Bounding box of the marked pixels (x1, y1 exclusive).
    let (mut x0, mut y0, mut x1, mut y1) = (w, h, 0, 0);
    for (i, &m) in mask.data.iter().enumerate() {
        if m > 0 {
            let (x, y) = (i % w, i / w);
            x0 = x0.min(x);
            y0 = y0.min(y);
            x1 = x1.max(x + 1);
            y1 = y1.max(y + 1);
        }
    }
    if x1 == 0 {
        return Err(RetouchError::EmptyMask);
    }
    let size = model.size() as usize;
    if size == 0 {
        return Err(RetouchError::Model("model size is zero".into()));
    }
    let pad = ((x1 - x0).max(y1 - y0) / 2).max(MIN_PAD);
    let padded_w = (x1 + pad).min(w) - x0.saturating_sub(pad);
    let padded_h = (y1 + pad).min(h) - y0.saturating_sub(pad);
    let side = padded_w.max(padded_h);
    let (rw, rh) = (side.min(w), side.min(h));
    let rx0 = ((x0 + x1) / 2).saturating_sub(rw / 2).min(w - rw);
    let ry0 = ((y0 + y1) / 2).saturating_sub(rh / 2).min(h - rh);

    // Step 1: copy the crop, scale it (aspect kept) and pad it to size x size.
    let mut crop = Vec::with_capacity(rw * rh * 4);
    let mut crop_mask = Vec::with_capacity(rw * rh);
    for y in ry0..ry0 + rh {
        let o = y * w + rx0;
        crop.extend_from_slice(&image.rgba[o * 4..(o + rw) * 4]);
        crop_mask.extend_from_slice(&mask.data[o..o + rw]);
    }
    let long = rw.max(rh);
    let sw = ((rw * size + long / 2) / long).clamp(1, size);
    let sh = ((rh * size + long / 2) / long).clamp(1, size);
    let crop_img =
        RgbaImage::from_raw(rw as u32, rh as u32, crop).ok_or(RetouchError::SizeMismatch)?;
    let scaled = imageops::resize(&crop_img, sw as u32, sh as u32, FilterType::Triangle);
    drop(crop_img);
    let mut canvas = vec![0u8; size * size * 4];
    for y in 0..size {
        let sy = reflect(y, sh);
        for x in 0..size {
            let sx = reflect(x, sw);
            let from = (sy * sw + sx) * 4;
            let to = (y * size + x) * 4;
            canvas[to..to + 4].copy_from_slice(&scaled.as_raw()[from..from + 4]);
        }
    }
    let mut region = vec![0u8; sw * sh];
    for y in 0..rh {
        let (my0, my1) = (y * sh / rh, ((y + 1) * sh).div_ceil(rh).min(sh));
        for x in 0..rw {
            if crop_mask[y * rw + x] == 0 {
                continue;
            }
            let (mx0, mx1) = (x * sw / rw, ((x + 1) * sw).div_ceil(rw).min(sw));
            for my in my0..my1 {
                region[my * sw + mx0..my * sw + mx1].fill(255);
            }
        }
    }
    // Dilate inside the picture part only; the padding stays unmasked.
    dilate(&mut region, sw, sh, 2);
    let mut small_mask = vec![0u8; size * size];
    for y in 0..sh {
        small_mask[y * size..y * size + sw].copy_from_slice(&region[y * sw..(y + 1) * sw]);
    }
    let small = Picture {
        width: size as u32,
        height: size as u32,
        rgba: canvas,
    };
    let small_mask = Mask {
        width: size as u32,
        height: size as u32,
        data: small_mask,
    };
    ctx.progress(Progress::of(1, 4, ""));
    ctx.check()?;

    // Step 2: the model.
    let filled = model.inpaint(&small, &small_mask)?;
    if filled.width as usize != size || filled.height as usize != size || !valid(&filled) {
        return Err(RetouchError::Model("wrong output size".into()));
    }
    ctx.progress(Progress::of(2, 4, ""));
    ctx.check()?;

    // Step 3: cut the padding off and scale back to crop size.
    let filled = RgbaImage::from_raw(size as u32, size as u32, filled.rgba)
        .ok_or(RetouchError::SizeMismatch)?;
    let cut = imageops::crop_imm(&filled, 0, 0, sw as u32, sh as u32).to_image();
    drop(filled);
    let back = imageops::resize(&cut, rw as u32, rh as u32, FilterType::Triangle);
    ctx.progress(Progress::of(3, 4, ""));
    ctx.check()?;

    // Step 4: blend RGB inside the mask with an inward feather.
    let dist = distance_to_unmasked(&crop_mask, rw, rh);
    let mut out = image.clone();
    for y in 0..rh {
        for x in 0..rw {
            let i = y * rw + x;
            if crop_mask[i] == 0 {
                continue;
            }
            let alpha = (dist[i] / FEATHER).clamp(0.0, 1.0);
            let o = ((ry0 + y) * w + rx0 + x) * 4;
            let fill = back.as_raw()[i * 4..i * 4 + 3].iter();
            for (dst, &f) in out.rgba[o..o + 3].iter_mut().zip(fill) {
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
fn distance_to_unmasked(raw: &[u8], w: usize, h: usize) -> Vec<f32> {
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
/// unique name `<16 hex>.png`, via `<name>.tmp-<pid>` (flushed and synced to
/// disk) + rename; nothing is left behind on error. Returns the final path.
pub fn write_png(picture: &Picture, dir: &Path) -> Result<PathBuf, RetouchError> {
    use image::ImageEncoder;
    use image::codecs::png::{CompressionType, FilterType as PngFilter, PngEncoder};
    use std::hash::{BuildHasher, Hasher};
    use std::io::Write;
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);

    let werr = |path: &Path, e: &dyn std::fmt::Display| RetouchError::Write {
        path: path.to_path_buf(),
        message: e.to_string(),
    };
    std::fs::create_dir_all(dir).map_err(|e| werr(dir, &e))?;
    if !valid(picture) {
        return Err(werr(dir, &"picture buffer has the wrong length"));
    }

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
        let write = || -> Result<(), String> {
            let file = std::fs::File::create_new(&tmp).map_err(|e| e.to_string())?;
            let mut writer = std::io::BufWriter::new(file);
            PngEncoder::new_with_quality(&mut writer, CompressionType::Fast, PngFilter::Adaptive)
                .write_image(
                    &picture.rgba,
                    picture.width,
                    picture.height,
                    image::ExtendedColorType::Rgba8,
                )
                .map_err(|e| e.to_string())?;
            writer.flush().map_err(|e| e.to_string())?;
            writer.get_ref().sync_all().map_err(|e| e.to_string())?;
            std::fs::rename(&tmp, &path).map_err(|e| e.to_string())
        };
        if let Err(message) = write() {
            let _ = std::fs::remove_file(&tmp);
            return Err(RetouchError::Write { path, message });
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

    /// Records what the model receives, then behaves like `FlatInpainter`.
    struct Recorder(Mutex<Vec<(Picture, Mask)>>);

    impl Inpainter for Recorder {
        fn size(&self) -> u32 {
            64
        }
        fn inpaint(&self, image: &Picture, mask: &Mask) -> Result<Picture, RetouchError> {
            self.0.lock().unwrap().push((image.clone(), mask.clone()));
            FlatInpainter.inpaint(image, mask)
        }
    }

    /// Cancels the job from inside the model.
    struct Canceller(clipforge_jobs::CancellationToken);

    impl Inpainter for Canceller {
        fn size(&self) -> u32 {
            64
        }
        fn inpaint(&self, image: &Picture, _: &Mask) -> Result<Picture, RetouchError> {
            self.0.cancel();
            Ok(image.clone())
        }
    }

    fn pixel(p: &Picture, x: usize, y: usize) -> [u8; 4] {
        let o = (y * p.width as usize + x) * 4;
        [p.rgba[o], p.rgba[o + 1], p.rgba[o + 2], p.rgba[o + 3]]
    }

    #[test]
    fn model_gets_an_undistorted_square() {
        // Thin mask: the padded box is 2:1, the model crop must still be square.
        let pic = gradient(1000, 800);
        let mask = rect_mask(1000, 800, 400, 400, 200, 2);
        let rec = Arc::new(Recorder(Mutex::new(Vec::new())));
        let r2 = Arc::clone(&rec);
        let (out, _) = in_job(false, move |ctx| remove(&pic, &mask, &*r2, ctx));
        out.unwrap();
        let calls = rec.0.lock().unwrap();
        let (img, _) = &calls[0];
        // 400x400 source pixels -> 64: 6.25 source px per model px on both axes.
        let step = |c: usize, a: (usize, usize), b: (usize, usize)| {
            f64::from(pixel(img, b.0, b.1)[c]) - f64::from(pixel(img, a.0, a.1)[c])
        };
        let per_px_x = step(0, (10, 32), (50, 32)) / 40.0 / (255.0 / 1000.0);
        let per_px_y = step(1, (32, 10), (32, 50)) / 40.0 / (255.0 / 800.0);
        assert!((per_px_x - 6.25).abs() < 0.4, "x scale {per_px_x}");
        assert!((per_px_y - 6.25).abs() < 0.4, "y scale {per_px_y}");
    }

    #[test]
    fn small_picture_is_padded_not_stretched() {
        // 300x40: the square does not fit, so the crop is 84x40 padded to 64x64.
        let pic = gradient(300, 40);
        let mask = rect_mask(300, 40, 140, 15, 20, 10);
        let rec = Arc::new(Recorder(Mutex::new(Vec::new())));
        let (p2, m2, r2) = (pic.clone(), mask.clone(), Arc::clone(&rec));
        let (out, _) = in_job(false, move |ctx| remove(&p2, &m2, &*r2, ctx));
        let out = out.unwrap();
        let (changed, _) = check(&pic, &out, &mask);
        assert!(changed > 0);
        let calls = rec.0.lock().unwrap();
        let (_, small_mask) = &calls[0];
        // The crop is 84x40, so 40/84*64 = 30 rows of picture; the padding rows carry no mask.
        assert!(small_mask.data[..64 * 30].iter().any(|&m| m > 0));
        assert!(small_mask.data[64 * 30..].iter().all(|&m| m == 0));
    }

    #[test]
    fn thin_line_survives_the_downscale() {
        let (w, h) = (1000, 800);
        let mut pic = Picture {
            width: w,
            height: h,
            rgba: vec![0; (w * h * 4) as usize],
        };
        for px in pic.rgba.as_chunks_mut::<4>().0.iter_mut() {
            px[3] = 255;
        }
        for x in 100..900usize {
            let o = (400 * w as usize + x) * 4;
            pic.rgba[o..o + 3].fill(255);
        }
        let mask = rect_mask(w, h, 100, 400, 800, 1);
        let rec = Arc::new(Recorder(Mutex::new(Vec::new())));
        let (p2, m2, r2) = (pic.clone(), mask.clone(), Arc::clone(&rec));
        let (out, _) = in_job(false, move |ctx| remove(&p2, &m2, &*r2, ctx));
        let out = out.unwrap();
        let (changed, masked) = check(&pic, &out, &mask);
        assert_eq!(changed, masked);
        assert!(rec.0.lock().unwrap()[0].1.data.iter().any(|&m| m > 0));
    }

    #[test]
    fn fill_values_and_alpha() {
        let (w, h) = (120u32, 90u32);
        let mut pic = Picture {
            width: w,
            height: h,
            rgba: vec![0; (w * h * 4) as usize],
        };
        for px in pic.rgba.as_chunks_mut::<4>().0.iter_mut() {
            px.copy_from_slice(&[200, 100, 50, 128]);
        }
        let mask = rect_mask(w, h, 40, 30, 40, 30);
        let out = run(&pic, &mask).unwrap();
        // Well inside the mask the fill (mean of the unmasked pixels) is complete.
        assert_eq!(pixel(&out, 60, 45), [200, 100, 50, 128]);
        // Different background: interior gets the mean colour, alpha stays.
        for (i, px) in pic.rgba.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            if mask.data[i] > 0 {
                px.copy_from_slice(&[0, 0, 0, 77]);
            }
        }
        let out = run(&pic, &mask).unwrap();
        let p = pixel(&out, 60, 45);
        assert!(
            p[0].abs_diff(200) <= 1 && p[1].abs_diff(100) <= 1 && p[2].abs_diff(50) <= 1,
            "{p:?}"
        );
        assert_eq!(p[3], 77);
    }

    #[test]
    fn flat_inpainter_fills_with_the_mean() {
        let image = Picture {
            width: 2,
            height: 2,
            rgba: vec![
                10, 20, 30, 255, 30, 40, 50, 255, 0, 0, 0, 255, 99, 99, 99, 255,
            ],
        };
        let mask = Mask {
            width: 2,
            height: 2,
            data: vec![0, 0, 255, 255],
        };
        let out = FlatInpainter.inpaint(&image, &mask).unwrap();
        assert_eq!(&out.rgba[..8], &image.rgba[..8]);
        assert_eq!(&out.rgba[8..12], &[20, 30, 40, 255]);
        assert_eq!(&out.rgba[12..], &[20, 30, 40, 255]);
    }

    #[test]
    fn cancelling_inside_the_model_cancels() {
        let pic = gradient(100, 100);
        let mask = rect_mask(100, 100, 40, 40, 10, 10);
        let (r, progress) = in_job(false, move |ctx| {
            remove(&pic, &mask, &Canceller(ctx.token.clone()), ctx)
        });
        assert!(matches!(r, Err(RetouchError::Cancelled)));
        assert_eq!(progress.len(), 2);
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
