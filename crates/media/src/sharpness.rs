//! Sharpness metric: variance of the 4-neighbour Laplacian on a grey
//! picture, log-mapped to a score 0..=100, with fixed traffic-light
//! thresholds (#30) and an enlargement penalty.
//!
//! Calibration (V_REF 15000, GREEN_MIN 55, YELLOW_MIN 30). Measured on four
//! CC0 Wikimedia Commons photos (not committed) decoded at 1024 px long
//! edge, grey, Laplacian variance (3-pass box blur of radius r):
//!
//! | photo                                          | r0   | r1   | r2  | r3  | r5  |
//! |------------------------------------------------|------|------|-----|-----|-----|
//! | Autumn_Forest_Path_with_Tall_Trees.jpg         | 4614 | 21.3 | 3.1 | 1.8 | 1.5 |
//! | Ehrenbach,_apple_trees_against_forest.jpg      | 6409 | 20.9 | 3.5 | 1.9 | 1.4 |
//! | 20190202_Nagasaki_skyline-1.jpg                | 4666 | 33.6 | 5.0 | 2.1 | 1.3 |
//! | Portrait_head_of_a_woman_MET_DP333712.jpg      |  285 |  5.7 | 1.6 | 1.0 | 0.7 |
//!
//! (all from commons.wikimedia.org, 1920 px thumbnails, the portrait the
//! 3000x4000 original). Scores with V_REF 15000: originals 88/91/88/59, r1
//! 32/32/37/20, r2 and beyond 20 or less. So camera-like sharp photos land
//! around 90 (not saturated), a mild blur is SlightlyBlurry, a clear blur
//! TooBlurry. The tests pin this with a deterministic photo-like synthetic
//! scene (value-noise texture, gradient, an edge) whose variances match
//! the photos (5100 / 21.5 / 3.7 / 2.1). Strong soft-background portraits
//! score low by nature of the metric. Variance floors at about 1 from
//! 8-bit quantisation, so scores flatten for radius >= 3.

/// Long edge (px) of the decode the library score is measured on.
pub const ANALYSIS_EDGE: u32 = 1024;
/// Laplacian variance that maps to score 100 (log scale).
pub const V_REF: f64 = 15000.0;
/// Score at or above which a picture is [`Level::Sharp`].
pub const GREEN_MIN: u8 = 55;
/// Score at or above which a picture is [`Level::SlightlyBlurry`].
pub const YELLOW_MIN: u8 = 30;

/// Traffic-light sharpness level.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum Level {
    Sharp,
    SlightlyBlurry,
    TooBlurry,
}

impl Level {
    /// Level of a score using the fixed thresholds.
    pub fn of(score: u8) -> Level {
        if score >= GREEN_MIN {
            Level::Sharp
        } else if score >= YELLOW_MIN {
            Level::SlightlyBlurry
        } else {
            Level::TooBlurry
        }
    }

    /// True for `SlightlyBlurry` and `TooBlurry`.
    pub fn is_blurry(self) -> bool {
        self != Level::Sharp
    }

    /// 0 Sharp, 1 SlightlyBlurry, 2 TooBlurry (Slint ints).
    pub fn index(self) -> i32 {
        match self {
            Level::Sharp => 0,
            Level::SlightlyBlurry => 1,
            Level::TooBlurry => 2,
        }
    }
}

/// Rec.601 luma of tightly packed RGBA8.
pub fn grey(rgba: &[u8], width: u32, height: u32) -> Vec<u8> {
    let n = (width as usize) * (height as usize);
    rgba.as_chunks::<4>()
        .0
        .iter()
        .take(n)
        .map(|p| {
            let y = 299 * u32::from(p[0]) + 587 * u32::from(p[1]) + 114 * u32::from(p[2]);
            ((y + 500) / 1000) as u8
        })
        .collect()
}

/// Variance of the 4-neighbour Laplacian over the interior pixels, mapped
/// to `round(100 * ln(1+v) / ln(1+V_REF))` clamped to 0..=100. Pictures with
/// a side < 3 px score 0.
pub fn score_grey(grey: &[u8], width: u32, height: u32) -> u8 {
    let (w, h) = (width as usize, height as usize);
    if w < 3 || h < 3 || grey.len() < w * h {
        return 0;
    }
    let (mut sum, mut sum_sq) = (0.0f64, 0.0f64);
    for y in 1..h - 1 {
        for x in 1..w - 1 {
            let i = y * w + x;
            let l = 4 * i32::from(grey[i])
                - i32::from(grey[i - 1])
                - i32::from(grey[i + 1])
                - i32::from(grey[i - w])
                - i32::from(grey[i + w]);
            let l = f64::from(l);
            sum += l;
            sum_sq += l * l;
        }
    }
    let n = ((w - 2) * (h - 2)) as f64;
    let mean = sum / n;
    let var = (sum_sq / n - mean * mean).max(0.0);
    let s = 100.0 * var.ln_1p() / V_REF.ln_1p();
    s.round().clamp(0.0, 100.0) as u8
}

/// Score of a region (x, y, w, h in px) of an RGBA picture; the region is
/// first box-downscaled so its long edge is at most [`ANALYSIS_EDGE`].
pub fn score_region(rgba: &[u8], width: u32, height: u32, region: (u32, u32, u32, u32)) -> u8 {
    let (rx, ry, rw, rh) = region;
    let x1 = rx.saturating_add(rw).min(width);
    let y1 = ry.saturating_add(rh).min(height);
    if rx >= x1 || ry >= y1 || rgba.len() < (width as usize) * (height as usize) * 4 {
        return 0;
    }
    let (rw, rh) = (x1 - rx, y1 - ry);
    let full = grey(rgba, width, height);
    let stride = width as usize;
    let f = rw.max(rh).div_ceil(ANALYSIS_EDGE).max(1) as usize;
    let (ow, oh) = (rw as usize / f, rh as usize / f);
    if ow == 0 || oh == 0 {
        return 0;
    }
    let mut out = Vec::with_capacity(ow * oh);
    for oy in 0..oh {
        for ox in 0..ow {
            let mut acc = 0u32;
            for dy in 0..f {
                let row = (ry as usize + oy * f + dy) * stride + rx as usize + ox * f;
                acc += full[row..row + f]
                    .iter()
                    .map(|&v| u32::from(v))
                    .sum::<u32>();
            }
            out.push(((acc + (f * f / 2) as u32) / (f * f) as u32) as u8);
        }
    }
    score_grey(&out, ow as u32, oh as u32)
}

/// Enlargement penalty (#30 AC8): `enlargement` = output px per source px
/// (> 1 means upscaled). <= 1 or NaN: unchanged; else `round(score / enlargement)`.
pub fn penalised(score: u8, enlargement: f64) -> u8 {
    if enlargement.is_nan() || enlargement <= 1.0 {
        return score;
    }
    (f64::from(score) / enlargement).round().clamp(0.0, 255.0) as u8
}

#[cfg(test)]
mod tests {
    use super::*;

    const W: u32 = 1024;
    const H: u32 = 768;

    struct Lcg(u64);
    impl Lcg {
        fn next(&mut self) -> u32 {
            self.0 = self
                .0
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (self.0 >> 33) as u32
        }
    }

    fn scene(w: u32, h: u32) -> Vec<u8> {
        let mut g = vec![128u8; (w * h) as usize];
        let mut r = Lcg(42);
        for _ in 0..40 {
            let x0 = r.next() % w;
            let y0 = r.next() % h;
            let x1 = (x0 + 20 + r.next() % 200).min(w);
            let y1 = (y0 + 20 + r.next() % 200).min(h);
            let v = (r.next() % 256) as u8;
            for y in y0..y1 {
                for x in x0..x1 {
                    g[(y * w + x) as usize] = v;
                }
            }
        }
        g
    }

    /// Box blur in f32; rounded once at the end so 8-bit rounding noise
    /// does not dominate the Laplacian variance of heavily blurred pictures.
    fn box_blur(g: &[u8], w: u32, h: u32, radius: i32, passes: u32) -> Vec<u8> {
        let (w, h) = (w as i32, h as i32);
        let mut cur: Vec<f32> = g.iter().map(|&v| f32::from(v)).collect();
        for _ in 0..passes {
            let mut next = cur.clone();
            for y in 0..h {
                for x in 0..w {
                    let (mut s, mut n) = (0f32, 0f32);
                    for dy in -radius..=radius {
                        for dx in -radius..=radius {
                            let xx = (x + dx).clamp(0, w - 1);
                            let yy = (y + dy).clamp(0, h - 1);
                            s += cur[(yy * w + xx) as usize];
                            n += 1.0;
                        }
                    }
                    next[(y * w + x) as usize] = s / n;
                }
            }
            cur = next;
        }
        cur.iter().map(|v| v.round() as u8).collect()
    }

    fn score_of(g: &[u8]) -> u8 {
        score_grey(g, W, H)
    }

    #[test]
    fn score_decreases_with_blur_radius() {
        // Beyond radius 4 the 8-bit quantisation floor of the Laplacian
        // variance (about 0.4) dominates, so strictness holds for 0..=4 and
        // the rest only has to stay at or below the radius-3 score.
        let base = scene(W, H);
        let mut prev = score_of(&base);
        let mut at3 = 0;
        for r in 1..=6 {
            let s = score_of(&box_blur(&base, W, H, r, 3));
            if r <= 4 {
                assert!(s < prev, "radius {r}: {s} !< {prev}");
                prev = s;
            } else {
                assert!(s <= at3, "radius {r}: {s} > {at3}");
            }
            if r == 3 {
                at3 = s;
            }
        }
    }

    #[test]
    fn flat_and_tiny_score_zero() {
        assert_eq!(score_grey(&vec![128; 100 * 100], 100, 100), 0);
        assert_eq!(score_grey(&[0, 255, 255, 0], 2, 2), 0);
    }

    #[test]
    fn level_thresholds() {
        assert_eq!(Level::of(GREEN_MIN), Level::Sharp);
        assert_eq!(Level::of(GREEN_MIN - 1), Level::SlightlyBlurry);
        assert_eq!(Level::of(YELLOW_MIN), Level::SlightlyBlurry);
        assert_eq!(Level::of(YELLOW_MIN - 1), Level::TooBlurry);
    }

    #[test]
    fn level_index_and_blurry() {
        assert_eq!(Level::Sharp.index(), 0);
        assert_eq!(Level::SlightlyBlurry.index(), 1);
        assert_eq!(Level::TooBlurry.index(), 2);
        assert!(!Level::Sharp.is_blurry());
        assert!(Level::SlightlyBlurry.is_blurry());
        assert!(Level::TooBlurry.is_blurry());
    }

    #[test]
    fn penalty() {
        assert_eq!(penalised(80, 1.0), 80);
        assert_eq!(penalised(80, 0.5), 80);
        assert_eq!(penalised(80, 2.0), 40);
        assert_eq!(penalised(80, f64::INFINITY), 0);
        assert_eq!(penalised(80, f64::NAN), 80);
    }

    #[test]
    fn grey_is_rec601() {
        let px = [
            255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 255, 255,
        ];
        let g = grey(&px, 4, 1);
        for (got, want) in g.iter().zip([76i32, 150, 29, 255]) {
            assert!((i32::from(*got) - want).abs() <= 1, "{got} vs {want}");
        }
    }

    fn to_rgba(g: &[u8]) -> Vec<u8> {
        g.iter().flat_map(|&v| [v, v, v, 255]).collect()
    }

    #[test]
    fn region_downscales_wide_strip() {
        let (w, h) = (4000u32, 20u32);
        let rgba = to_rgba(&scene(w, h));
        let s = score_region(&rgba, w, h, (0, 0, w, h));
        assert!(s <= 100);
    }

    #[test]
    fn region_matches_grey_when_small() {
        let g = scene(W, H);
        let rgba = to_rgba(&g);
        let (x, y, w, h) = (100u32, 50u32, 600u32, 500u32);
        let mut sub = Vec::new();
        for yy in y..y + h {
            sub.extend_from_slice(&g[(yy * W + x) as usize..(yy * W + x + w) as usize]);
        }
        assert_eq!(
            score_region(&rgba, W, H, (x, y, w, h)),
            score_grey(&sub, w, h)
        );
    }

    /// Photo-like scene: value-noise octaves (fine texture to broad tone),
    /// a vertical sky gradient and a few soft-cornered edges.
    fn photo_scene(w: u32, h: u32) -> Vec<u8> {
        // (lattice cell px, amplitude); calibrated against real photos.
        const AMPS: [(u32, f32); 6] = [
            (1, 26.0),
            (2, 32.0),
            (4, 32.0),
            (8, 16.0),
            (16, 16.0),
            (32, 12.0),
        ];
        let mut r = Lcg(7);
        let mut acc = vec![0f32; (w * h) as usize];
        for &(cell, amp) in &AMPS {
            let (gw, gh) = (w / cell + 2, h / cell + 2);
            let lat: Vec<f32> = (0..gw * gh)
                .map(|_| (r.next() % 2001) as f32 / 1000.0 - 1.0)
                .collect();
            for y in 0..h {
                for x in 0..w {
                    let (fx, fy) = (
                        (x % cell) as f32 / cell as f32,
                        (y % cell) as f32 / cell as f32,
                    );
                    let (gx, gy) = ((x / cell) as usize, (y / cell) as usize);
                    let at = |i: usize, j: usize| lat[j * gw as usize + i];
                    let top = at(gx, gy) * (1.0 - fx) + at(gx + 1, gy) * fx;
                    let bot = at(gx, gy + 1) * (1.0 - fx) + at(gx + 1, gy + 1) * fx;
                    acc[(y * w + x) as usize] += amp * (top * (1.0 - fy) + bot * fy);
                }
            }
        }
        let mut g = vec![0u8; (w * h) as usize];
        for y in 0..h {
            for x in 0..w {
                let base = 90.0 + 80.0 * y as f32 / h as f32;
                let edge = if x > w / 3 && x < w / 2 && y > h / 4 {
                    -50.0
                } else {
                    0.0
                };
                g[(y * w + x) as usize] =
                    (base + edge + acc[(y * w + x) as usize]).clamp(0.0, 255.0) as u8;
            }
        }
        g
    }

    fn photo_score(radius: i32) -> u8 {
        let g = photo_scene(W, H);
        if radius == 0 {
            return score_of(&g);
        }
        score_of(&box_blur(&g, W, H, radius, 3))
    }

    #[test]
    fn photo_like_scene_is_sharp_but_not_saturated() {
        let s = photo_score(0);
        assert!((70..=95).contains(&s), "score {s}");
        assert_eq!(Level::of(s), Level::Sharp);
    }

    #[test]
    fn photo_like_scene_levels_follow_blur() {
        assert_eq!(Level::of(photo_score(1)), Level::SlightlyBlurry);
        for r in [2, 3, 5] {
            assert_eq!(Level::of(photo_score(r)), Level::TooBlurry, "radius {r}");
        }
    }
}
