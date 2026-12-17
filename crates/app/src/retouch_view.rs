//! View model of the "Remove objects" window (#28): brush strokes, the
//! phases of a removal, Keep / Try again chaining, and the maths that turns
//! strokes into a full-resolution mask and a tinted preview overlay. Free of
//! any window code (AGENTS.md rule 11).
//!
//! Stroke coordinates are fractions (0..=1) of the picture as shown, i.e.
//! with the library turn applied; the radius is a fraction of the longer
//! shown side.
// Until the window (ST-30) uses it.
#![allow(dead_code)]

use clipforge_core::project::Quarter;
use clipforge_retouch::Mask;

/// One brush stroke.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Stroke {
    /// Fraction of the longer shown side.
    pub(crate) radius: f32,
    /// Shown fractions.
    pub(crate) points: Vec<(f32, f32)>,
}

/// Why a removal or save failed; the window maps each to a text.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum FailKind {
    Unreadable,
    Model,
    ModelMissing,
    Size,
    Save,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Phase {
    Brushing,
    Running { progress: f32 },
    Preview,
    Saving,
    Failed(FailKind),
}

pub(crate) const BRUSH_MIN: f32 = 0.005;
pub(crate) const BRUSH_MAX: f32 = 0.2;
pub(crate) const BRUSH_DEFAULT: f32 = 0.03;

#[derive(Clone, Debug)]
pub(crate) struct Session {
    pub(crate) phase: Phase,
    pub(crate) strokes: Vec<Stroke>,
    pub(crate) brush: f32,
    /// Passes the user has kept.
    pub(crate) kept: usize,
    /// Library turn of the picture.
    pub(crate) turn: Quarter,
    drawing: bool,
}

impl Session {
    pub(crate) fn new(turn: Quarter) -> Session {
        Session {
            phase: Phase::Brushing,
            strokes: Vec::new(),
            brush: BRUSH_DEFAULT,
            kept: 0,
            turn,
            drawing: false,
        }
    }

    fn brushing(&self) -> bool {
        self.phase == Phase::Brushing
    }

    pub(crate) fn begin_stroke(&mut self, x: f32, y: f32) {
        if !self.brushing() || !(x.is_finite() && y.is_finite()) {
            return;
        }
        self.strokes.push(Stroke {
            radius: self.brush,
            points: vec![clamp_point(x, y)],
        });
        self.drawing = true;
    }

    pub(crate) fn extend_stroke(&mut self, x: f32, y: f32) {
        if !self.brushing() || !self.drawing || !(x.is_finite() && y.is_finite()) {
            return;
        }
        if let Some(s) = self.strokes.last_mut() {
            s.points.push(clamp_point(x, y));
        }
    }

    /// The strokes of the current pass.
    pub(crate) fn strokes(&self) -> &[Stroke] {
        &self.strokes
    }

    pub(crate) fn end_stroke(&mut self) {
        self.drawing = false;
    }

    pub(crate) fn undo_stroke(&mut self) {
        if self.brushing() {
            self.strokes.pop();
            self.drawing = false;
        }
    }

    pub(crate) fn clear_strokes(&mut self) {
        if self.brushing() {
            self.strokes.clear();
            self.drawing = false;
        }
    }

    pub(crate) fn set_brush(&mut self, size: f32) {
        self.brush = size.clamp(BRUSH_MIN, BRUSH_MAX);
    }

    pub(crate) fn can_remove(&self) -> bool {
        self.brushing() && !self.strokes.is_empty()
    }

    pub(crate) fn start(&mut self) {
        if self.can_remove() {
            self.drawing = false;
            self.phase = Phase::Running { progress: 0.0 };
        }
    }

    pub(crate) fn progress(&mut self, f: f32) {
        if let Phase::Running { progress } = &mut self.phase
            && f.is_finite()
        {
            *progress = f.clamp(0.0, 1.0);
        }
    }

    /// `Err(None)` means the removal was cancelled.
    pub(crate) fn finished(&mut self, outcome: Result<(), Option<FailKind>>) {
        if !matches!(self.phase, Phase::Running { .. }) {
            return;
        }
        self.phase = match outcome {
            Ok(()) => Phase::Preview,
            Err(None) => Phase::Brushing,
            Err(Some(k)) => Phase::Failed(k),
        };
    }

    /// Starts saving the kept passes. Only with at least one kept pass; an
    /// unkept preview is discarded.
    pub(crate) fn saving(&mut self) {
        if self.has_changes()
            && matches!(
                self.phase,
                Phase::Brushing | Phase::Preview | Phase::Failed(_)
            )
        {
            self.drawing = false;
            self.phase = Phase::Saving;
        }
    }

    pub(crate) fn save_failed(&mut self, k: FailKind) {
        if self.phase == Phase::Saving {
            self.phase = Phase::Failed(k);
        }
    }

    pub(crate) fn dismiss_failure(&mut self) {
        if matches!(self.phase, Phase::Failed(_)) {
            self.phase = Phase::Brushing;
        }
    }

    /// Accepts the result of the pass and starts the next one on it.
    pub(crate) fn keep(&mut self) {
        if self.phase == Phase::Preview {
            self.strokes.clear();
            self.kept += 1;
            self.phase = Phase::Brushing;
        }
    }

    /// Throws the result away; the strokes stay for another go.
    pub(crate) fn try_again(&mut self) {
        if self.phase == Phase::Preview {
            self.phase = Phase::Brushing;
        }
    }

    pub(crate) fn has_changes(&self) -> bool {
        self.kept > 0
    }
}

/// Position of a shown fraction in the upright stored picture.
fn to_stored(turn: Quarter, (u, v): (f32, f32)) -> (f32, f32) {
    match turn {
        Quarter::None => (u, v),
        Quarter::Cw90 => (v, 1.0 - u),
        Quarter::Cw180 => (1.0 - u, 1.0 - v),
        Quarter::Cw270 => (1.0 - v, u),
    }
}

/// Keeps input points near the picture; the brush may reach in from outside.
fn clamp_point(x: f32, y: f32) -> (f32, f32) {
    let c = |v: f32| v.clamp(-BRUSH_MAX, 1.0 + BRUSH_MAX);
    (c(x), c(y))
}

/// Calls `dab(cx, cy)` (pixel coordinates) for round dabs every `radius / 2`
/// of path length (the distance carries across segments, so dense pointer
/// events do not multiply the work), at the first point and at the last.
/// `map` converts a point to pixels.
fn for_each_dab(
    stroke: &Stroke,
    radius_px: f32,
    map: impl Fn((f32, f32)) -> (f32, f32),
    mut dab: impl FnMut(f32, f32),
) {
    let step = (radius_px / 2.0).max(0.5);
    let mut prev: Option<(f32, f32)> = None;
    // Distance to walk before the next dab.
    let mut next_in = 0.0_f32;
    // Whether the last dab sits on the last point seen.
    let mut at_last = false;
    for &p in &stroke.points {
        let (x, y) = map(p);
        let Some((px, py)) = prev else {
            dab(x, y);
            prev = Some((x, y));
            next_in = step;
            at_last = true;
            continue;
        };
        let len = ((x - px).powi(2) + (y - py).powi(2)).sqrt();
        let mut d = next_in;
        at_last = false;
        while d <= len {
            let t = d / len;
            dab(px + (x - px) * t, py + (y - py) * t);
            at_last = d >= len;
            d += step;
        }
        next_in = d - len;
        prev = Some((x, y));
    }
    if let (Some((x, y)), false) = (prev, at_last) {
        dab(x, y);
    }
}

/// Calls `put(x, y)` for every pixel of the round dab at `(cx, cy)` that is
/// inside the `w` x `h` picture.
fn fill_dab(cx: f32, cy: f32, r: f32, w: u32, h: u32, mut put: impl FnMut(u32, u32)) {
    let x0 = (cx - r - 1.0).floor().max(0.0) as u32;
    let y0 = (cy - r - 1.0).floor().max(0.0) as u32;
    let x1 = ((cx + r + 1.0).ceil().max(0.0) as u32).min(w);
    let y1 = ((cy + r + 1.0).ceil().max(0.0) as u32).min(h);
    let r2 = r * r;
    for y in y0..y1 {
        for x in x0..x1 {
            let dx = x as f32 + 0.5 - cx;
            let dy = y as f32 + 0.5 - cy;
            if dx * dx + dy * dy <= r2 {
                put(x, y);
            }
        }
    }
}

/// Rasterises strokes (shown fractions) into a mask of the upright stored
/// picture (`width` x `height`), undoing the library `turn`. Values are 0 or 255.
pub(crate) fn rasterise(strokes: &[Stroke], turn: Quarter, width: u32, height: u32) -> Mask {
    let mut data = vec![0u8; width as usize * height as usize];
    let long = width.max(height) as f32;
    for s in strokes {
        let r = s.radius * long;
        let map = |p| {
            let (x, y) = to_stored(turn, p);
            (x * width as f32, y * height as f32)
        };
        for_each_dab(s, r, map, |cx, cy| {
            fill_dab(cx, cy, r, width, height, |x, y| {
                data[y as usize * width as usize + x as usize] = 255;
            });
        });
    }
    Mask {
        width,
        height,
        data,
    }
}

/// Stroke mask for the canvas overlay, in the SHOWN orientation (no turn
/// undone): 255 under the strokes, 0 elsewhere, `width` x `height` being the
/// shown picture (or a thumbnail of it). The window tints it with the accent.
pub(crate) fn overlay_mask(strokes: &[Stroke], width: u32, height: u32) -> Mask {
    rasterise(strokes, Quarter::None, width, height)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session_with_stroke() -> Session {
        let mut s = Session::new(Quarter::None);
        s.begin_stroke(0.5, 0.5);
        s.extend_stroke(0.6, 0.5);
        s.end_stroke();
        s
    }

    fn dab(x: f32, y: f32, radius: f32) -> Stroke {
        Stroke {
            radius,
            points: vec![(x, y)],
        }
    }

    fn count(m: &Mask) -> usize {
        m.data.iter().filter(|v| **v != 0).count()
    }

    #[test]
    fn keep_chains_passes_and_clears_strokes() {
        let mut s = session_with_stroke();
        assert!(s.can_remove());
        s.start();
        assert_eq!(s.phase, Phase::Running { progress: 0.0 });
        assert!(!s.can_remove());
        s.progress(0.5);
        assert_eq!(s.phase, Phase::Running { progress: 0.5 });
        s.finished(Ok(()));
        assert_eq!(s.phase, Phase::Preview);
        assert!(!s.has_changes());
        s.keep();
        assert_eq!(s.phase, Phase::Brushing);
        assert!(s.strokes.is_empty());
        assert_eq!(s.kept, 1);
        assert!(s.has_changes());
    }

    #[test]
    fn try_again_keeps_strokes() {
        let mut s = session_with_stroke();
        s.start();
        s.finished(Ok(()));
        s.try_again();
        assert_eq!(s.phase, Phase::Brushing);
        assert_eq!(s.strokes.len(), 1);
        assert_eq!(s.kept, 0);
    }

    #[test]
    fn cancel_and_failures() {
        let mut s = session_with_stroke();
        s.start();
        s.finished(Err(None));
        assert_eq!(s.phase, Phase::Brushing);
        assert_eq!(s.strokes.len(), 1);
        s.start();
        s.finished(Err(Some(FailKind::Unreadable)));
        assert_eq!(s.phase, Phase::Failed(FailKind::Unreadable));
        s.dismiss_failure();
        assert_eq!(s.phase, Phase::Brushing);
        assert_eq!(s.strokes.len(), 1);
    }

    fn kept_one() -> Session {
        let mut s = session_with_stroke();
        s.start();
        s.finished(Ok(()));
        s.keep();
        s
    }

    #[test]
    fn saving_and_save_failure() {
        let mut s = kept_one();
        s.saving();
        assert_eq!(s.phase, Phase::Saving);
        s.save_failed(FailKind::Save);
        assert_eq!(s.phase, Phase::Failed(FailKind::Save));
        // A retry after the failure is allowed.
        s.saving();
        assert_eq!(s.phase, Phase::Saving);
        // Not twice.
        s.progress(0.5);
        s.saving();
        assert_eq!(s.phase, Phase::Saving);
    }

    #[test]
    fn saving_needs_a_kept_pass_and_no_running_job() {
        let mut s = session_with_stroke();
        s.saving();
        assert_eq!(s.phase, Phase::Brushing);
        s.start();
        s.finished(Ok(()));
        s.saving();
        assert_eq!(s.phase, Phase::Preview);
        let mut s = kept_one();
        s.begin_stroke(0.2, 0.2);
        s.start();
        s.saving();
        assert!(matches!(s.phase, Phase::Running { .. }));
    }

    #[test]
    fn wrong_phase_calls_do_nothing() {
        let mut s = session_with_stroke();
        s.keep();
        s.try_again();
        s.dismiss_failure();
        s.save_failed(FailKind::Save);
        s.finished(Ok(()));
        s.progress(0.5);
        assert_eq!(s.phase, Phase::Brushing);
        assert_eq!(s.kept, 0);
        s.start();
        s.begin_stroke(0.3, 0.3);
        s.extend_stroke(0.4, 0.4);
        s.undo_stroke();
        s.clear_strokes();
        s.start();
        s.keep();
        assert!(matches!(s.phase, Phase::Running { .. }));
        assert_eq!(s.strokes.len(), 1);
        assert_eq!(s.strokes[0].points.len(), 2);
    }

    #[test]
    fn extend_needs_an_open_stroke() {
        let mut s = Session::new(Quarter::None);
        s.extend_stroke(0.5, 0.5);
        assert!(s.strokes.is_empty());
        s.begin_stroke(0.1, 0.1);
        s.end_stroke();
        s.extend_stroke(0.5, 0.5);
        assert_eq!(s.strokes[0].points.len(), 1);
    }

    #[test]
    fn two_keeps_count_two() {
        let mut s = kept_one();
        s.begin_stroke(0.4, 0.4);
        s.end_stroke();
        s.start();
        s.finished(Ok(()));
        s.keep();
        assert_eq!(s.kept, 2);
    }

    #[test]
    fn progress_is_clamped_and_ignores_non_finite() {
        let mut s = session_with_stroke();
        s.start();
        s.progress(7.0);
        assert_eq!(s.phase, Phase::Running { progress: 1.0 });
        s.progress(-1.0);
        assert_eq!(s.phase, Phase::Running { progress: 0.0 });
        s.progress(0.4);
        s.progress(f32::NAN);
        s.progress(f32::INFINITY);
        assert_eq!(s.phase, Phase::Running { progress: 0.4 });
    }

    #[test]
    fn input_points_are_clamped_near_the_picture() {
        let mut s = Session::new(Quarter::None);
        s.begin_stroke(-5.0, 9.0);
        s.extend_stroke(f32::NAN, 0.5);
        assert_eq!(s.strokes[0].points, vec![(-BRUSH_MAX, 1.0 + BRUSH_MAX)]);
        assert_eq!(s.strokes().len(), 1);
    }

    #[test]
    fn dabs_are_spaced_by_path_length_not_by_events() {
        // 1000 points 0.5 px apart: 500 px long, radius 20 px => step 10 px.
        let stroke = Stroke {
            radius: 0.02,
            points: (0..1000).map(|i| (i as f32 * 0.5 / 1000.0, 0.5)).collect(),
        };
        let mut n = 0;
        for_each_dab(&stroke, 20.0, |(x, y)| (x * 1000.0, y), |_, _| n += 1);
        assert!((49..=52).contains(&n), "{n}");
    }

    #[test]
    fn dabs_include_first_and_last_point() {
        let stroke = Stroke {
            radius: 0.02,
            points: vec![(0.0, 0.0), (0.3, 0.0), (0.35, 0.0)],
        };
        let mut v = Vec::new();
        for_each_dab(&stroke, 20.0, |(x, y)| (x * 100.0, y), |x, _| v.push(x));
        assert_eq!(v.first(), Some(&0.0));
        assert!((v.last().copied().unwrap_or(0.0) - 35.0).abs() < 1e-3);
        // Consecutive dabs are never further apart than the step.
        assert!(v.windows(2).all(|w| w[1] - w[0] <= 10.0 + 1e-3));
    }

    #[test]
    fn can_remove_needs_strokes_and_brushing() {
        let mut s = Session::new(Quarter::None);
        assert!(!s.can_remove());
        s.begin_stroke(0.1, 0.1);
        assert!(s.can_remove());
        s.start();
        assert!(!s.can_remove());
    }

    #[test]
    fn brush_is_clamped() {
        let mut s = Session::new(Quarter::None);
        s.set_brush(5.0);
        assert_eq!(s.brush, BRUSH_MAX);
        s.set_brush(0.0);
        assert_eq!(s.brush, BRUSH_MIN);
        s.set_brush(0.1);
        assert_eq!(s.brush, 0.1);
    }

    #[test]
    fn undo_and_clear() {
        let mut s = session_with_stroke();
        s.begin_stroke(0.1, 0.1);
        s.end_stroke();
        assert_eq!(s.strokes.len(), 2);
        s.undo_stroke();
        assert_eq!(s.strokes.len(), 1);
        s.clear_strokes();
        assert!(s.strokes.is_empty());
        assert!(!s.can_remove());
    }

    #[test]
    fn strokes_use_the_brush_size_at_their_start() {
        let mut s = Session::new(Quarter::None);
        s.set_brush(0.1);
        s.begin_stroke(0.5, 0.5);
        s.set_brush(0.02);
        s.extend_stroke(0.6, 0.5);
        assert_eq!(s.strokes[0].radius, 0.1);
    }

    #[test]
    fn rasterise_one_dab_is_a_centred_disc() {
        let m = rasterise(&[dab(0.5, 0.5, 0.05)], Quarter::None, 1000, 800);
        let expected = std::f64::consts::PI * 50.0 * 50.0;
        let got = count(&m) as f64;
        assert!((got - expected).abs() / expected < 0.05, "{got}");
        assert_eq!(m.data[400 * 1000 + 500], 255);
        assert_eq!(m.data[400 * 1000 + 100], 0);
        assert!(m.data.iter().all(|v| *v == 0 || *v == 255));
    }

    #[test]
    fn rasterise_stroke_has_no_gap() {
        let s = Stroke {
            radius: 0.02,
            points: vec![(0.1, 0.5), (0.9, 0.5)],
        };
        let m = rasterise(&[s], Quarter::None, 1000, 800);
        for x in 100..900 {
            assert_eq!(m.data[400 * 1000 + x], 255, "gap at {x}");
        }
    }

    #[test]
    fn rasterise_undoes_the_library_turn() {
        // Shown (0.2, 0.3) on a 1000 x 800 stored picture.
        let cases = [
            (Quarter::None, (200, 240)),
            (Quarter::Cw90, (300, 640)),
            (Quarter::Cw180, (800, 560)),
            (Quarter::Cw270, (700, 160)),
        ];
        for (turn, (cx, cy)) in cases {
            let m = rasterise(&[dab(0.2, 0.3, 0.02)], turn, 1000, 800);
            assert_eq!(m.data[cy * 1000 + cx], 255, "{turn:?}");
            // Round: the extent is the same in x and y (r = 20 px).
            let cols: Vec<usize> = (0..1000).filter(|x| m.data[cy * 1000 + x] != 0).collect();
            let rows: Vec<usize> = (0..800).filter(|y| m.data[y * 1000 + cx] != 0).collect();
            let (c0, c1) = (cols[0], cols[cols.len() - 1]);
            let (r0, r1) = (rows[0], rows[rows.len() - 1]);
            assert!(c1 - c0 >= 38 && c1 - c0 <= 41, "{turn:?} {c0}..{c1}");
            assert!(r1 - r0 >= 38 && r1 - r0 <= 41, "{turn:?} {r0}..{r1}");
            let expected = std::f64::consts::PI * 400.0;
            assert!((count(&m) as f64 - expected).abs() / expected < 0.05);
        }
    }

    #[test]
    fn rasterise_has_no_gap_near_the_brush_edge() {
        let s = Stroke {
            radius: 0.02,
            points: vec![(0.1, 0.5), (0.9, 0.5)],
        };
        let m = rasterise(&[s], Quarter::None, 1000, 800);
        // r = 20 px: rows up to 18 px off the line are covered all along.
        for dy in [-18_i32, 18] {
            let row = (400 + dy) as usize;
            for x in 100..900 {
                assert_eq!(m.data[row * 1000 + x], 255, "gap at {x},{dy}");
            }
        }
    }

    #[test]
    fn rasterise_clips_outside_points() {
        let s = Stroke {
            radius: 0.05,
            points: vec![(-0.5, 0.5), (1.5, 0.5), (2.0, 2.0), (-1.0, -1.0)],
        };
        let m = rasterise(&[s], Quarter::None, 100, 80);
        assert_eq!(m.data.len(), 8000);
        assert_eq!(m.data[40 * 100 + 50], 255);
    }

    #[test]
    fn overlay_mask_is_the_shown_orientation() {
        let m = overlay_mask(&[dab(0.2, 0.3, 0.05)], 100, 80);
        assert_eq!((m.width, m.height), (100, 80));
        assert_eq!(m.data[24 * 100 + 20], 255);
        assert_eq!(m.data[60 * 100 + 80], 0);
        assert!(m.data.iter().all(|v| *v == 0 || *v == 255));
    }
}
