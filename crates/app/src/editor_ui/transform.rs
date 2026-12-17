//! Transform mode wiring of the editor, #27: the handles on the monitor, the
//! live preview while dragging and one undo step per drag or nudge. Works on
//! a photo clip or, in cell mode (#34), on one photo cell of a collage.
//! Part of `editor_ui`; works on the same `Inner` state.

use clipforge_core::timeline::placements;
use clipforge_core::{Motion, Project, Transform};
use slint::{ComponentHandle, ModelRc, VecModel};

use super::Inner;
use super::framing::{TransformSpace, TransformTarget};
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
    pub(super) target: TransformTarget,
    /// The space the drag runs in (the cell, or the whole frame).
    pub(super) space: TransformSpace,
    pub(super) start: Transform,
    pub(super) handle: Handle,
    /// Where the drag began, in fractions of the space.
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
        let Some(index) = self.transform_target().map(TransformTarget::index) else {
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
    pub(super) fn transform_base(&self, index: usize) -> Option<clipforge_core::transform::Area> {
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
        let Some(target) = self.transform_target() else {
            return;
        };
        let Some(space) = self.transform_space(target) else {
            return;
        };
        let start = self.target_transform(target);
        let g = transform_edit::geometry(start, space.base, space.aspect);
        let zoom = self
            .state()
            .map_or(1.0, |w| w.global::<EditorState>().get_monitor_zoom());
        let p = transform_edit::to_cell(space.cell, p);
        let tolerance = transform_edit::cell_tolerance(space.cell, hit_tolerance(zoom));
        let Some(handle) = transform_edit::hit(&g, p, space.aspect, tolerance) else {
            return;
        };
        self.transform_drag = Some(TransformDrag {
            target,
            space,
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
        let (t, snapped) = transform_edit::drag(
            drag.start,
            drag.handle,
            drag.from,
            transform_edit::to_cell(drag.space.cell, p),
            drag.space.base,
            drag.space.aspect,
            !no_snap,
        );
        drag.current = t;
        drag.snapped = snapped;
        self.transform_drag = Some(drag);
        self.snapshot = std::sync::Arc::new(self.preview_project());
        self.preview_dirty = true;
        self.sync_transform_view();
    }

    fn transform_release(&mut self) {
        let Some(drag) = self.transform_drag.take() else {
            return;
        };
        self.apply_transform(drag.target, drag.current);
        self.snapshot = std::sync::Arc::new(self.preview_project());
        self.preview_dirty = true;
    }

    /// Arrow keys: one `SetTransform` (or `SetCollage`) per key press.
    pub(super) fn transform_nudge(&mut self, dx: i32, dy: i32, big: bool) {
        if !self.transform_mode || self.transform_drag.is_some() {
            return;
        }
        let Some(target) = self.transform_target() else {
            return;
        };
        let t = transform_edit::nudge(self.target_transform(target), dx, dy, big);
        self.apply_transform(target, t);
        self.snapshot = std::sync::Arc::new(self.preview_project());
    }

    /// The preview shows the clip being edited without its Ken Burns motion
    /// and with the transform being dragged.
    pub(super) fn apply_transform_preview(&self, p: &mut Project) {
        if !self.transform_mode {
            return;
        }
        if let Some(index) = self.transform_target().map(TransformTarget::index)
            && let Some(c) = p.clips.get_mut(index)
        {
            c.motion = Motion::None;
        }
        let Some(d) = &self.transform_drag else {
            return;
        };
        match d.target {
            TransformTarget::Clip { index } => {
                if let Some(c) = p.clips.get_mut(index) {
                    c.transform = d.current;
                }
            }
            TransformTarget::Cell { index, cell } => {
                if let Some(clipforge_core::ClipSource::Collage { collage, .. }) =
                    p.clips.get_mut(index).map(|c| &mut c.source)
                {
                    let mut framing = collage.framing_of(cell);
                    framing.transform = d.current;
                    collage.set_framing(cell, framing);
                }
            }
        }
    }

    /// Writes what the overlay draws into `EditorState.transform-view`.
    pub(super) fn sync_transform_view(&self) {
        let Some(w) = self.state() else { return };
        let s = w.global::<EditorState>();
        if !self.transform_mode {
            return;
        }
        let Some(target) = self.transform_target() else {
            return;
        };
        let Some(space) = self.transform_space(target) else {
            return;
        };
        let t = self
            .transform_drag
            .as_ref()
            .map_or(self.target_transform(target), |d| d.current);
        let g = transform_edit::geometry(t, space.base, space.aspect);
        let snapped = self.transform_drag.as_ref().map(|d| d.snapped);
        let pt = |p: (f64, f64)| {
            let p = transform_edit::to_frame(space.cell, p);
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
            cell_x: space.cell.x as f32,
            cell_y: space.cell.y as f32,
            cell_w: space.cell.width as f32,
            cell_h: space.cell.height as f32,
            cell_mode: matches!(target, TransformTarget::Cell { .. }),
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

/// Transform mode on a collage cell (#34).
#[cfg(test)]
mod cell_tests {
    use clipforge_core::{ClipSource, Quarter, RefKind, Ticks, Transform};
    use slint::ComponentHandle;

    use super::TransformTarget;
    use crate::editor_ui::EditorController;
    use crate::editor_view::{self, transform_edit};
    use crate::test_support::{TestEnv, env};
    use crate::ui::EditorState;

    /// Editor with one collage of a landscape and a portrait photo, selected.
    fn collage_editor(e: &TestEnv) -> EditorController {
        let ids = e.import(&["photo_landscape.jpg", "photo_portrait.png"], None);
        let c = e.editor();
        c.add_media_handle()(ids);
        e.run_jobs();
        {
            let mut i = c.inner.borrow_mut();
            let all: Vec<usize> = (0..i.project.clips.len()).collect();
            let (cmd, _) = editor_view::make_collage(&i.project, &all).unwrap();
            i.apply(cmd);
            let clips = i.project.clips.clone();
            i.selection.click(&clips, 0, false, false);
        }
        c
    }

    fn state(e: &TestEnv) -> EditorState<'_> {
        e.window.global::<EditorState>()
    }

    /// Centre of cell `cell` as fractions of the frame.
    fn cell_centre(i: &crate::editor_ui::Inner, cell: usize) -> (f32, f32) {
        let col = i.project.clips[0].as_collage().unwrap();
        let aspect = i.project.settings.aspect.ratio();
        let c = editor_view::cell_fractions(col.layout, col.spacing, aspect)[cell];
        ((c.x + c.width / 2.0) as f32, (c.y + c.height / 2.0) as f32)
    }

    fn framing(i: &crate::editor_ui::Inner, cell: usize) -> clipforge_core::CellFraming {
        i.project.clips[0].as_collage().unwrap().framing_of(cell)
    }

    fn enter(i: &mut crate::editor_ui::Inner, cell: usize) {
        let id = i.project.clips[0].id;
        i.menu_cell = Some((id, cell));
        i.transform_menu_cell();
        assert_eq!(
            i.transform_target(),
            Some(TransformTarget::Cell { index: 0, cell })
        );
        assert!(i.transform_mode);
    }

    #[test]
    fn the_cell_menu_starts_transform_on_that_cell() {
        let e = env();
        let c = collage_editor(&e);
        let mut i = c.inner.borrow_mut();
        let id = i.project.clips[0].id;
        i.menu_cell = Some((id, 1));
        assert!(i.can_transform_menu_cell());
        enter(&mut i, 1);
        let s = state(&e);
        assert!(s.get_transform_mode() && s.get_transform_available());
        let v = s.get_transform_view();
        assert!(v.cell_mode);
        assert!(v.cell_w > 0.0 && v.cell_w < 1.0, "the cell, not the frame");
    }

    #[test]
    fn a_video_cell_cannot_be_transformed() {
        let e = env();
        let c = collage_editor(&e);
        let mut i = c.inner.borrow_mut();
        let col = i.project.clips[0].as_collage().unwrap().clone();
        let media = col.slots[1];
        i.project.media.get_mut(&media).unwrap().kind = RefKind::Video;
        let id = i.project.clips[0].id;
        i.menu_cell = Some((id, 1));
        assert!(!i.can_transform_menu_cell());
        i.enter_cell_transform(1);
        assert!(!i.transform_mode);
        let p = cell_centre(&i, 1);
        i.picture_double_clicked(p.0, p.1);
        assert!(!i.transform_mode, "double-click on a video cell");
    }

    #[test]
    fn double_click_starts_transform_on_the_photo_under_the_pointer() {
        let e = env();
        let c = collage_editor(&e);
        let mut i = c.inner.borrow_mut();
        let p = cell_centre(&i, 1);
        i.picture_double_clicked(p.0, p.1);
        assert_eq!(
            i.transform_target(),
            Some(TransformTarget::Cell { index: 0, cell: 1 })
        );
        i.set_transform_mode(false);
        assert!(!i.transform_mode);
        // Outside every cell: nothing.
        i.picture_double_clicked(-0.5, 0.5);
        assert!(!i.transform_mode);
    }

    #[test]
    fn double_click_on_a_single_photo_clip_starts_clip_mode() {
        let e = env();
        let ids = e.import(&["photo_landscape.jpg"], None);
        let c = e.editor();
        c.add_media_handle()(ids);
        e.run_jobs();
        let mut i = c.inner.borrow_mut();
        i.picture_double_clicked(0.5, 0.5);
        assert!(!i.transform_mode, "nothing selected");
        let clips = i.project.clips.clone();
        i.selection.click(&clips, 0, false, false);
        i.picture_double_clicked(0.5, 0.5);
        assert_eq!(
            i.transform_target(),
            Some(TransformTarget::Clip { index: 0 })
        );
        assert!(i.transform_mode);
    }

    #[test]
    fn playback_and_a_new_selection_leave_cell_mode() {
        let e = env();
        let c = collage_editor(&e);
        let mut i = c.inner.borrow_mut();
        enter(&mut i, 0);
        i.set_playing(true);
        assert!(!i.transform_mode);
        i.set_playing(false);
        enter(&mut i, 0);
        i.selection.clear();
        i.sync_timeline();
        assert!(!i.transform_mode, "selection gone");
        assert!(i.transform_cell.is_none());
    }

    #[test]
    fn a_collage_that_lost_the_cell_leaves_cell_mode() {
        let e = env();
        let c = collage_editor(&e);
        let mut i = c.inner.borrow_mut();
        enter(&mut i, 1);
        let mut col = i.project.clips[0].as_collage().unwrap().clone();
        col.slots.truncate(1);
        col.normalise_framing();
        i.project.clips[0].source = match i.project.clips[0].source.clone() {
            ClipSource::Collage { .. } => ClipSource::Collage {
                collage: col,
                duration: Ticks::from_seconds(3),
            },
            other => other,
        };
        i.sync_timeline();
        assert!(!i.transform_mode);
    }

    #[test]
    fn a_corner_drag_zooms_the_cell_in_one_undo_step() {
        let e = env();
        let c = collage_editor(&e);
        let mut i = c.inner.borrow_mut();
        enter(&mut i, 1);
        let target = i.transform_target().unwrap();
        let space = i.transform_space(target).unwrap();
        let g = transform_edit::geometry(Transform::IDENTITY, space.base, space.aspect);
        let corner = transform_edit::to_frame(space.cell, g.corners[2]);
        let (cx, cy) = (corner.0 as f32, corner.1 as f32);
        i.transform_pointer(0, cx, cy, false);
        assert!(i.transform_drag.is_some(), "the corner is hit");
        i.transform_pointer(1, cx + 0.02, cy + 0.02, true);
        assert!(framing(&i, 1).transform.is_identity(), "preview only");
        i.transform_pointer(1, cx + 0.05, cy + 0.05, true);
        i.transform_pointer(2, cx + 0.05, cy + 0.05, true);
        let after = framing(&i, 1).transform;
        assert!(after.zoom > 10_000, "zoomed in: {after:?}");
        assert!(framing(&i, 0).is_plain(), "other cell untouched");
        i.undo();
        assert!(framing(&i, 1).is_plain(), "one drag, one undo step");
    }

    #[test]
    fn a_body_drag_snaps_to_the_cell_centre_unless_cmd_or_ctrl() {
        let e = env();
        let c = collage_editor(&e);
        let mut i = c.inner.borrow_mut();
        enter(&mut i, 1);
        let (cx, cy) = cell_centre(&i, 1);
        i.transform_pointer(0, cx, cy, false);
        i.transform_pointer(1, cx + 0.002, cy + 0.002, false);
        let snapped = i.transform_drag.as_ref().unwrap().current;
        assert_eq!(snapped.x, 0, "snapped to the centre");
        assert!(
            snapped.y.abs() < 10,
            "snapped (centre or edge): {snapped:?}"
        );
        i.transform_pointer(1, cx + 0.002, cy + 0.002, true);
        let free = i.transform_drag.as_ref().unwrap().current;
        assert!(free.x != 0 && free.y.abs() >= 10, "{free:?}");
        i.transform_pointer(2, cx, cy, true);
    }

    #[test]
    fn the_rotate_knob_snaps_to_a_quarter_turn() {
        let e = env();
        let c = collage_editor(&e);
        let mut i = c.inner.borrow_mut();
        enter(&mut i, 1);
        let target = i.transform_target().unwrap();
        let space = i.transform_space(target).unwrap();
        let g = transform_edit::geometry(Transform::IDENTITY, space.base, space.aspect);
        let knob = transform_edit::to_frame(space.cell, g.knob);
        i.transform_pointer(0, knob.0 as f32, knob.1 as f32, false);
        assert!(i.transform_drag.is_some(), "the knob is hit");
        // 88 degrees clockwise from up, in the cell's pixel proportions.
        let a = space.aspect;
        let centre = (g.centre.0 * a, g.centre.1);
        let r = 0.3;
        let rad = 88.0_f64.to_radians();
        let q = ((centre.0 + r * rad.sin()) / a, centre.1 - r * rad.cos());
        let q = transform_edit::to_frame(space.cell, q);
        i.transform_pointer(1, q.0 as f32, q.1 as f32, false);
        let t = i.transform_drag.as_ref().unwrap().current;
        let angle = transform_edit::geometry(t, space.base, space.aspect).angle_degrees;
        assert!((angle - 90.0).abs() < 1e-6, "angle {angle}");
        i.transform_pointer(2, q.0 as f32, q.1 as f32, false);
        assert!(framing(&i, 1).transform.angle != 0);
    }

    #[test]
    fn an_arrow_step_is_one_undo_step() {
        let e = env();
        let c = collage_editor(&e);
        let mut i = c.inner.borrow_mut();
        enter(&mut i, 0);
        i.transform_nudge(1, 0, false);
        i.transform_nudge(1, 0, false);
        assert!(framing(&i, 0).transform.x > 0);
        i.undo();
        assert!(framing(&i, 0).transform.x > 0, "only the second is undone");
        i.undo();
        assert!(framing(&i, 0).is_plain());
    }

    #[test]
    fn the_inspector_shows_and_edits_the_cell() {
        let e = env();
        let c = collage_editor(&e);
        let mut i = c.inner.borrow_mut();
        enter(&mut i, 1);
        assert_eq!(state(&e).get_transform_zoom_text().as_str(), "100");
        assert!(!state(&e).get_can_reset_transform());
        i.transform_typed(0, "150");
        assert_eq!(framing(&i, 1).transform.zoom, 15_000);
        assert!(framing(&i, 0).is_plain());
        assert_eq!(state(&e).get_transform_zoom_text().as_str(), "150");
        assert!(state(&e).get_can_reset_transform());
        i.undo();
        assert!(framing(&i, 1).is_plain());
    }

    #[test]
    fn reset_clears_the_cell_transform_and_keeps_its_turn() {
        let e = env();
        let c = collage_editor(&e);
        let mut i = c.inner.borrow_mut();
        enter(&mut i, 1);
        i.transform_typed(0, "150");
        let id = i.project.clips[0].id;
        i.menu_cell = Some((id, 1));
        i.cell_rotate(1);
        assert_eq!(framing(&i, 1).turn, Quarter::Cw90);
        i.reset_transform();
        let f = framing(&i, 1);
        assert!(f.transform.is_identity());
        assert_eq!(f.turn, Quarter::Cw90, "the turn stays");
    }
}
