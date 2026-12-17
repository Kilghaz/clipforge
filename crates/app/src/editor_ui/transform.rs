//! Transform mode wiring of the editor, #27: the handles on the monitor, the
//! live preview while dragging and one undo step per drag or nudge.
//! Part of `editor_ui`; works on the same `Inner` state.

use clipforge_core::timeline::placements;
use clipforge_core::{Motion, Project, Transform};
use slint::{ComponentHandle, ModelRc, VecModel};

use super::Inner;
use crate::editor_view::transform_edit::{self, Handle, Snapped};
use crate::ui::{EditorState, TransformPoint, TransformView};

/// How close (frame-height fraction, about 8 px on the monitor) the pointer
/// has to be to a handle.
const HIT_TOLERANCE: f64 = 0.025;

/// Hit tolerance in frame fractions at monitor zoom `zoom` (fraction of
/// Fit, clamped to 0.1..=1.0): the picture is smaller on screen when the
/// monitor is zoomed out, so the same pixels cover more of it.
fn hit_tolerance(zoom: f32) -> f64 {
    HIT_TOLERANCE / f64::from(zoom.clamp(0.1, 1.0))
}

/// A drag of the picture or one of its handles in progress. Nothing is in
/// the project until release; the preview shows `current`.
#[derive(Clone, Debug)]
pub(super) struct TransformDrag {
    pub(super) index: usize,
    pub(super) start: Transform,
    pub(super) handle: Handle,
    pub(super) from: (f64, f64),
    pub(super) current: Transform,
    pub(super) snapped: Snapped,
}

impl Inner {
    /// Transform mode just turned on or off: seek into the clip, drop a
    /// drag in progress, and redraw the preview (no Ken Burns while editing).
    pub(super) fn transform_mode_changed(&mut self) {
        if self.transform_mode {
            self.seek_into_transform_clip();
        } else {
            self.transform_drag = None;
        }
        self.snapshot = std::sync::Arc::new(self.preview_project());
        self.preview_dirty = true;
    }

    /// The playhead moves to the middle of the clip when it is not inside
    /// the clip's own span.
    fn seek_into_transform_clip(&mut self) {
        let Some(index) = self.transform_target() else {
            return;
        };
        let Some(p) = placements(&self.project.clips).get(index).copied() else {
            return;
        };
        if !p.contains(self.playhead) {
            self.playhead = p.start + p.duration() / 2;
            self.sync_transport();
        }
    }

    /// The picture box of clip `index` before its transform, as fractions of
    /// the frame.
    fn transform_base(&self, index: usize) -> Option<clipforge_core::transform::Area> {
        let clip = self.project.clips.get(index)?;
        let (mut w, mut h) = self.project.media_ref(clip.media)?.pixel_size?;
        let rotate = self.project.clip_rotation(clip);
        if rotate.swaps_dimensions() {
            std::mem::swap(&mut w, &mut h);
        }
        let aspect = self.project.settings.aspect.ratio();
        Some(transform_edit::base_area(
            (w, h),
            aspect,
            clip.fit,
            self.project.crop_for(clip.media, rotate),
        ))
    }

    /// Pointer on the transform overlay: kind 0 down, 1 move, 2 up, in
    /// frame fractions. `no_snap`: Cmd / Ctrl held.
    pub(super) fn transform_pointer(&mut self, kind: i32, x: f32, y: f32, no_snap: bool) {
        if !self.transform_mode {
            return;
        }
        let p = (f64::from(x), f64::from(y));
        match kind {
            0 => self.transform_press(p),
            1 => self.transform_move(p, no_snap),
            _ => self.transform_release(),
        }
    }

    fn transform_press(&mut self, p: (f64, f64)) {
        let Some(index) = self.transform_target() else {
            return;
        };
        let Some(base) = self.transform_base(index) else {
            return;
        };
        let aspect = self.project.settings.aspect.ratio();
        let start = self.project.clips[index].transform;
        let g = transform_edit::geometry(start, base, aspect);
        let zoom = self
            .state()
            .map_or(1.0, |w| w.global::<EditorState>().get_monitor_zoom());
        let Some(handle) = transform_edit::hit(&g, p, aspect, hit_tolerance(zoom)) else {
            return;
        };
        self.transform_drag = Some(TransformDrag {
            index,
            start,
            handle,
            from: p,
            current: start,
            snapped: Snapped::default(),
        });
    }

    fn transform_move(&mut self, p: (f64, f64), no_snap: bool) {
        let Some(mut drag) = self.transform_drag.take() else {
            return;
        };
        if let Some(base) = self.transform_base(drag.index) {
            let aspect = self.project.settings.aspect.ratio();
            let (t, snapped) = transform_edit::drag(
                drag.start,
                drag.handle,
                drag.from,
                p,
                base,
                aspect,
                !no_snap,
            );
            drag.current = t;
            drag.snapped = snapped;
        }
        self.transform_drag = Some(drag);
        self.snapshot = std::sync::Arc::new(self.preview_project());
        self.preview_dirty = true;
        self.sync_transform_view();
    }

    fn transform_release(&mut self) {
        let Some(drag) = self.transform_drag.take() else {
            return;
        };
        self.apply_transform(drag.index, drag.current);
        self.snapshot = std::sync::Arc::new(self.preview_project());
        self.preview_dirty = true;
    }

    /// Arrow keys: one `SetTransform` per key press.
    pub(super) fn transform_nudge(&mut self, dx: i32, dy: i32, big: bool) {
        if !self.transform_mode || self.transform_drag.is_some() {
            return;
        }
        let Some(index) = self.transform_target() else {
            return;
        };
        let t = transform_edit::nudge(self.project.clips[index].transform, dx, dy, big);
        self.apply_transform(index, t);
        self.snapshot = std::sync::Arc::new(self.preview_project());
    }

    /// The preview shows the clip being edited without its Ken Burns motion
    /// and with the transform being dragged.
    pub(super) fn apply_transform_preview(&self, p: &mut Project) {
        if !self.transform_mode {
            return;
        }
        if let Some(index) = self.transform_target()
            && let Some(c) = p.clips.get_mut(index)
        {
            c.motion = Motion::None;
        }
        if let Some(d) = &self.transform_drag
            && let Some(c) = p.clips.get_mut(d.index)
        {
            c.transform = d.current;
        }
    }

    /// Writes what the overlay draws into `EditorState.transform-view`.
    pub(super) fn sync_transform_view(&self) {
        let Some(w) = self.state() else { return };
        let s = w.global::<EditorState>();
        if !self.transform_mode {
            return;
        }
        let Some(index) = self.transform_target() else {
            return;
        };
        let Some(base) = self.transform_base(index) else {
            return;
        };
        let t = self
            .transform_drag
            .as_ref()
            .map_or(self.project.clips[index].transform, |d| d.current);
        let aspect = self.project.settings.aspect.ratio();
        let g = transform_edit::geometry(t, base, aspect);
        let snapped = self.transform_drag.as_ref().map(|d| d.snapped);
        let pt = |p: (f64, f64)| {
            #[allow(clippy::cast_possible_truncation)]
            let v = TransformPoint {
                x: p.0 as f32,
                y: p.1 as f32,
            };
            v
        };
        #[allow(clippy::cast_possible_truncation)]
        let view = TransformView {
            corners: ModelRc::new(VecModel::from(g.corners.map(pt).to_vec())),
            edges: ModelRc::new(VecModel::from(g.edges.map(pt).to_vec())),
            knob: pt(g.knob),
            centre: pt(g.centre),
            angle: g.angle_degrees as f32,
            guide_x: snapped.is_some_and(|s| s.x),
            guide_y: snapped.is_some_and(|s| s.y),
        };
        s.set_transform_view(view);
    }
}

#[cfg(test)]
mod tests {
    use super::{HIT_TOLERANCE, hit_tolerance};
    use clipforge_core::Ticks;
    use slint::{ComponentHandle, Model};

    use crate::test_support::{TestEnv, env};
    use crate::ui::EditorState;

    #[test]
    fn the_hit_tolerance_grows_when_the_monitor_is_zoomed_out() {
        assert!((hit_tolerance(1.0) - HIT_TOLERANCE).abs() < 1e-6);
        assert!((hit_tolerance(0.5) - 2.0 * HIT_TOLERANCE).abs() < 1e-6);
        // Clamped to 0.1..=1.0.
        assert!((hit_tolerance(0.01) - 10.0 * HIT_TOLERANCE).abs() < 1e-6);
        assert!((hit_tolerance(3.0) - HIT_TOLERANCE).abs() < 1e-6);
    }

    /// Editor with `names` on the timeline.
    fn setup(env: &TestEnv, names: &[&str]) -> crate::editor_ui::EditorController {
        let ids = env.import(names, None);
        let c = env.editor();
        c.add_media_handle()(ids);
        env.run_jobs();
        c
    }

    fn one_photo(e: &TestEnv) -> crate::editor_ui::EditorController {
        let c = setup(e, &["photo_landscape.jpg"]);
        {
            let mut i = c.inner.borrow_mut();
            let clips = i.project.clips.clone();
            i.selection.click(&clips, 0, false, false);
            i.set_transform_mode(true);
            assert!(i.transform_mode);
        }
        c
    }

    #[test]
    fn entering_transform_mode_seeks_into_the_clip() {
        let e = env();
        let c = setup(&e, &["photo_landscape.jpg", "photo_landscape.jpg"]);
        let mut i = c.inner.borrow_mut();
        let clips = i.project.clips.clone();
        i.selection.click(&clips, 1, false, false);
        i.playhead = Ticks::ZERO;
        i.set_transform_mode(true);
        let p = clipforge_core::timeline::placements(&i.project.clips)[1];
        assert!(p.contains(i.playhead), "playhead {:?} in {p:?}", i.playhead);
        // Already inside: stays.
        let inside = p.start + Ticks::from_seconds_f64(0.1);
        i.playhead = inside;
        i.set_transform_mode(true);
        assert_eq!(i.playhead, inside);
    }

    #[test]
    fn a_body_drag_is_one_undo_step() {
        let e = env();
        let c = one_photo(&e);
        let mut i = c.inner.borrow_mut();
        i.transform_pointer(0, 0.5, 0.5, false);
        i.transform_pointer(1, 0.52, 0.51, true);
        i.transform_pointer(1, 0.54, 0.52, true);
        i.transform_pointer(1, 0.55, 0.55, true);
        assert!(i.project.clips[0].transform.is_identity(), "not yet");
        i.transform_pointer(2, 0.55, 0.55, true);
        assert!(i.project.clips[0].transform.x > 0);
        i.undo();
        assert!(i.project.clips[0].transform.is_identity());
    }

    #[test]
    fn the_preview_follows_the_drag_before_release() {
        let e = env();
        let c = one_photo(&e);
        let mut i = c.inner.borrow_mut();
        i.transform_pointer(0, 0.5, 0.5, false);
        i.transform_pointer(1, 0.55, 0.55, true);
        let p = i.preview_project();
        assert!(p.clips[0].transform.x > 0);
        assert!(i.project.clips[0].transform.is_identity());
        assert!(i.snapshot.clips[0].transform.x > 0);
        assert!(i.preview_dirty);
        assert!(!i.transform_drag.is_none());
        assert!(
            e.window
                .global::<EditorState>()
                .get_transform_view()
                .corners
                .row_count()
                == 4
        );
    }

    #[test]
    fn cmd_ctrl_turns_snapping_off() {
        let e = env();
        let c = one_photo(&e);
        let mut i = c.inner.borrow_mut();
        i.transform_pointer(0, 0.5, 0.5, false);
        i.transform_pointer(1, 0.505, 0.5, false);
        i.transform_pointer(2, 0.505, 0.5, false);
        assert_eq!(i.project.clips[0].transform.x, 0, "snapped to the centre");
        i.transform_pointer(0, 0.5, 0.5, true);
        i.transform_pointer(1, 0.505, 0.5, true);
        i.transform_pointer(2, 0.505, 0.5, true);
        let x = i.project.clips[0].transform.x;
        assert!((1..=60).contains(&x), "exact move, got {x}");
    }

    #[test]
    fn nudges_are_one_step_each() {
        let e = env();
        let c = one_photo(&e);
        let mut i = c.inner.borrow_mut();
        i.transform_nudge(1, 0, false);
        i.transform_nudge(1, 0, false);
        let small = i.project.clips[0].transform.x;
        assert_eq!(small, 100);
        i.undo();
        assert_eq!(i.project.clips[0].transform.x, 50, "one step per nudge");
        i.undo();
        assert!(i.project.clips[0].transform.is_identity());
        i.redo();
        i.redo();
        i.transform_nudge(1, 0, true);
        assert_eq!(i.project.clips[0].transform.x - small, 500);
    }

    #[test]
    fn ken_burns_is_off_while_editing() {
        let e = env();
        let c = setup(&e, &["photo_landscape.jpg", "photo_landscape.jpg"]);
        let mut i = c.inner.borrow_mut();
        for clip in &mut i.project.clips {
            clip.motion = clipforge_core::Motion::ZoomIn;
        }
        assert_eq!(
            i.preview_project().clips[0].motion,
            clipforge_core::Motion::ZoomIn
        );
        let clips = i.project.clips.clone();
        i.selection.click(&clips, 0, false, false);
        i.set_transform_mode(true);
        let p = i.preview_project();
        assert_eq!(p.clips[0].motion, clipforge_core::Motion::None);
        assert_eq!(p.clips[1].motion, clipforge_core::Motion::ZoomIn);
        assert_eq!(i.project.clips[0].motion, clipforge_core::Motion::ZoomIn);
        i.set_transform_mode(false);
        assert_eq!(
            i.preview_project().clips[0].motion,
            clipforge_core::Motion::ZoomIn
        );
        assert_eq!(i.snapshot.clips[0].motion, clipforge_core::Motion::ZoomIn);
    }

    #[test]
    fn other_clips_of_the_same_photo_keep_their_framing() {
        let e = env();
        let c = setup(&e, &["photo_landscape.jpg", "photo_landscape.jpg"]);
        {
            let mut i = c.inner.borrow_mut();
            assert_eq!(i.project.clips[0].media, i.project.clips[1].media);
            let clips = i.project.clips.clone();
            i.selection.click(&clips, 0, false, false);
            i.set_transform_mode(true);
            i.transform_nudge(1, 0, true);
            assert!(i.project.clips[0].transform.x > 0);
            assert!(i.project.clips[1].transform.is_identity());
        }
    }

    #[test]
    fn a_press_outside_does_nothing() {
        let e = env();
        let c = one_photo(&e);
        let mut i = c.inner.borrow_mut();
        let before = i.history.undo_label();
        // Far outside every handle and the picture.
        i.transform_pointer(0, 5.0, 5.0, false);
        assert!(i.transform_drag.is_none());
        i.transform_pointer(1, 5.2, 5.0, false);
        i.transform_pointer(2, 5.2, 5.0, false);
        assert!(i.project.clips[0].transform.is_identity());
        assert_eq!(i.history.undo_label(), before);
        assert_eq!(i.selection.ids.len(), 1);
    }
}
