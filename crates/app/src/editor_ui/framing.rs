//! Framing (crop area) entry points of the editor, #26: the clip menu and
//! the inspector open the crop area window of a single photo clip.
//! Part of `editor_ui`; works on the same `Inner` state.

use clipforge_core::transform::Area;
use clipforge_core::{ClipSource, Command, Fit, MediaId, RefKind, Transform};
use slint::ComponentHandle;

use super::Inner;
use crate::editor_view::{self, transform_edit};
use crate::ui::EditorState;

/// What transform mode edits: a photo clip, or one photo cell of a collage
/// clip (#34).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum TransformTarget {
    Clip { index: usize },
    Cell { index: usize, cell: usize },
}

impl TransformTarget {
    /// Index of the clip the target lives on.
    pub(crate) fn index(self) -> usize {
        match self {
            Self::Clip { index } | Self::Cell { index, .. } => index,
        }
    }
}

/// The picture box the transform maths run in: the whole frame for a clip,
/// the cell for a collage cell.
#[derive(Copy, Clone, Debug)]
pub(super) struct TransformSpace {
    /// The picture before its transform, as fractions of the space.
    pub(super) base: Area,
    /// Width / height of the space in pixels.
    pub(super) aspect: f64,
    /// The space as fractions of the frame (the unit square for a clip).
    pub(super) cell: Area,
}

impl Inner {
    /// The photo behind the clip at `index`, if it is a single photo clip.
    fn photo_of(&self, index: usize) -> Option<MediaId> {
        let clip = self.project.clips.get(index)?;
        matches!(clip.source, ClipSource::Photo { .. }).then_some(clip.media)
    }

    /// Clip menu "Crop area…": the clicked clip, whatever is selected.
    pub(super) fn crop_menu_clip(&self) {
        let Some(w) = self.state() else { return };
        let index = w.global::<EditorState>().get_menu_clip_index();
        let Some(id) = usize::try_from(index).ok().and_then(|i| self.photo_of(i)) else {
            return;
        };
        self.open_crop_for(id);
    }

    /// Inspector "Crop area…": the one selected photo clip.
    pub(super) fn crop_selected_clip(&self) {
        let Some(id) = self.single_selected_photo() else {
            return;
        };
        self.open_crop_for(id);
    }

    /// Clip menu "Remove objects…": the clicked clip, whatever is selected.
    pub(super) fn retouch_menu_clip(&self) {
        let Some(w) = self.state() else { return };
        let index = w.global::<EditorState>().get_menu_clip_index();
        let Some(id) = usize::try_from(index).ok().and_then(|i| self.photo_of(i)) else {
            return;
        };
        self.open_retouch_for(id);
    }

    /// Inspector "Remove objects…": the one selected photo clip.
    pub(super) fn retouch_selected_clip(&self) {
        let Some(id) = self.single_selected_photo() else {
            return;
        };
        self.open_retouch_for(id);
    }

    /// Menu state for the clip at `index` (the clicked one, not the
    /// selection): (single photo or video clip, and it is a photo).
    pub(super) fn menu_clip_crop(&self, index: i32) -> (bool, bool) {
        let clip = usize::try_from(index)
            .ok()
            .and_then(|i| self.project.clips.get(i));
        let Some(clip) = clip else {
            return (false, false);
        };
        match clip.source {
            ClipSource::Photo { .. } => (true, self.in_library(clip.media)),
            ClipSource::Video { .. } => (true, false),
            _ => (false, false),
        }
    }

    /// Shows or hides the inspector's "Crop area…" button and writes the
    /// transform state (#27).
    pub(super) fn sync_framing(&self) {
        let Some(w) = self.state() else { return };
        let s = w.global::<EditorState>();
        let single = self
            .single_selected_photo()
            .is_some_and(|id| self.in_library(id));
        s.set_can_crop_single(single);
        s.set_can_retouch_single(single);
        let target = self.transform_target();
        s.set_transform_available(target.is_some());
        s.set_transform_mode(self.transform_mode && target.is_some());
        let selected = self.targets();
        s.set_can_reset_transform(match target {
            Some(t @ TransformTarget::Cell { .. }) => !self.target_transform(t).is_identity(),
            _ => editor_view::photo_targets(&self.project, &selected)
                .iter()
                .any(|&i| !self.project.clips[i].transform.is_identity()),
        });
        s.set_menu_cell_can_transform(self.can_transform_menu_cell());
        let t = target.map_or(Transform::IDENTITY, |t| self.target_transform(t));
        let [zoom, x, y, angle, left, top, right, bottom] = editor_view::transform_fields(t);
        s.set_transform_zoom_text(zoom.into());
        s.set_transform_x_text(x.into());
        s.set_transform_y_text(y.into());
        s.set_transform_angle_text(angle.into());
        s.set_transform_crop_left_text(left.into());
        s.set_transform_crop_top_text(top.into());
        s.set_transform_crop_right_text(right.into());
        s.set_transform_crop_bottom_text(bottom.into());
        self.sync_transform_view();
    }

    /// The one selected photo clip, or the photo cell of the one selected
    /// collage that transform mode edits: the target of the transform values.
    pub(super) fn transform_target(&self) -> Option<TransformTarget> {
        let [index] = self.targets().as_slice().try_into().ok()?;
        if self.photo_of(index).is_some() {
            return Some(TransformTarget::Clip { index });
        }
        let cell = self.transform_cell?;
        self.cell_photo(index, cell)?;
        Some(TransformTarget::Cell { index, cell })
    }

    /// The photo in cell `cell` of the collage clip at `index`.
    fn cell_photo(&self, index: usize, cell: usize) -> Option<MediaId> {
        let media = *self
            .project
            .clips
            .get(index)?
            .as_collage()?
            .slots
            .get(cell)?;
        let r = self.project.media_ref(media)?;
        (r.kind == RefKind::Photo).then_some(media)
    }

    /// The free transform of `target` as stored.
    pub(super) fn target_transform(&self, target: TransformTarget) -> Transform {
        match target {
            TransformTarget::Clip { index } => self.project.clips[index].transform,
            TransformTarget::Cell { index, cell } => self.project.clips[index]
                .as_collage()
                .map_or(Transform::IDENTITY, |c| c.framing_of(cell).transform),
        }
    }

    /// The picture box and its frame the transform maths of `target` run in.
    pub(super) fn transform_space(&self, target: TransformTarget) -> Option<TransformSpace> {
        let frame_aspect = self.project.settings.aspect.ratio();
        match target {
            TransformTarget::Clip { index } => Some(TransformSpace {
                base: self.transform_base(index)?,
                aspect: frame_aspect,
                cell: Area {
                    x: 0.0,
                    y: 0.0,
                    width: 1.0,
                    height: 1.0,
                },
            }),
            TransformTarget::Cell { index, cell } => {
                let collage = self.project.clips.get(index)?.as_collage()?;
                let c = *editor_view::cell_fractions(collage.layout, collage.spacing, frame_aspect)
                    .get(cell)?;
                if !(c.width > 0.0 && c.height > 0.0) {
                    return None;
                }
                let r = self.project.media_ref(*collage.slots.get(cell)?)?;
                let turn = r.rotate.plus(collage.framing_of(cell).turn);
                let (mut w, mut h) = r.pixel_size?;
                if turn.swaps_dimensions() {
                    std::mem::swap(&mut w, &mut h);
                }
                let aspect = c.width * frame_aspect / c.height;
                Some(TransformSpace {
                    base: transform_edit::base_area(
                        (w, h),
                        aspect,
                        Fit::Cover,
                        self.project.crop_for(r.id, turn),
                    ),
                    aspect,
                    cell: Area {
                        x: c.x,
                        y: c.y,
                        width: c.width,
                        height: c.height,
                    },
                })
            }
        }
    }

    /// Transform mode on or off for the one selected photo clip; stays off
    /// without a target.
    pub(super) fn set_transform_mode(&mut self, on: bool) {
        self.transform_cell = None;
        self.start_transform(on);
    }

    fn start_transform(&mut self, on: bool) {
        let target = self.transform_target();
        self.transform_mode = on && target.is_some();
        if !self.transform_mode {
            self.transform_cell = None;
        }
        self.transform_clip = target
            .filter(|_| on)
            .and_then(|t| self.project.clips.get(t.index()))
            .map(|c| c.id);
        self.transform_mode_changed();
        self.sync_framing();
    }

    /// Cell menu "Transform": edits cell `cell` of the selected collage.
    /// Nothing happens for a video or empty cell.
    pub(super) fn enter_cell_transform(&mut self, cell: usize) {
        let Some(index) = self.selected_collage() else {
            return;
        };
        if self.cell_photo(index, cell).is_none() {
            return;
        }
        self.transform_cell = Some(cell);
        self.start_transform(true);
    }

    /// Timeline and inspector cell menus "Transform": the cell the menu was
    /// opened for, selecting its collage first when another clip is selected.
    pub(super) fn transform_menu_cell(&mut self) {
        let Some((id, cell)) = self.menu_cell else {
            return;
        };
        let Some(index) = self.project.index_of(id) else {
            return;
        };
        if self.selected_collage() != Some(index) {
            let clips = self.project.clips.clone();
            self.selection.click(&clips, index, false, false);
            self.sync_timeline();
            self.sync_inspector();
        }
        self.enter_cell_transform(cell);
    }

    /// The menu cell holds a photo.
    pub(super) fn can_transform_menu_cell(&self) -> bool {
        let Some((id, cell)) = self.menu_cell else {
            return false;
        };
        self.project
            .index_of(id)
            .is_some_and(|index| self.cell_photo(index, cell).is_some())
    }

    /// Double-click on the monitor picture at (`x`, `y`) in frame fractions:
    /// one selected photo clip starts Transform; a selected collage starts
    /// it on the photo cell under the point; anything else does nothing.
    pub(super) fn picture_double_clicked(&mut self, x: f32, y: f32) {
        if self.transform_mode || self.playing {
            return;
        }
        if let Some(index) = self.selected_collage() {
            let Some(collage) = self.project.clips[index].as_collage() else {
                return;
            };
            let aspect = self.project.settings.aspect.ratio();
            let cells = editor_view::cell_fractions(collage.layout, collage.spacing, aspect);
            if let Some(cell) = editor_view::cell_at(&cells, f64::from(x), f64::from(y)) {
                self.enter_cell_transform(cell);
            }
        } else if self.transform_target().is_some() {
            self.set_transform_mode(true);
        }
    }

    /// Leaves transform mode when its target is no longer the one selected
    /// photo clip or cell (selection, clip or project changed), dropping a
    /// running drag and rebuilding the preview. Called before the inspector
    /// is synced.
    pub(super) fn drop_transform_mode_without_target(&mut self) {
        if !self.transform_mode {
            return;
        }
        let target = self.transform_target();
        let current = target
            .and_then(|t| self.project.clips.get(t.index()))
            .map(|c| c.id);
        let same_cell = match target {
            Some(TransformTarget::Cell { cell, .. }) => self.transform_cell == Some(cell),
            _ => self.transform_cell.is_none(),
        };
        if current.is_none() || current != self.transform_clip || !same_cell {
            self.transform_mode = false;
            self.transform_clip = None;
            self.transform_cell = None;
            self.transform_mode_changed();
        }
    }

    /// Sets the free transform of `target`: one undo step.
    pub(super) fn apply_transform(&mut self, target: TransformTarget, t: Transform) {
        if self.target_transform(target) == t {
            self.sync_framing();
            return;
        }
        match target {
            TransformTarget::Clip { index } => self.apply(Command::SetTransform {
                entries: vec![(index, t)],
            }),
            TransformTarget::Cell { index, cell } => {
                let Some(mut collage) = self.project.clips[index].as_collage().cloned() else {
                    return;
                };
                let mut framing = collage.framing_of(cell);
                framing.transform = t;
                collage.set_framing(cell, framing);
                self.apply(Command::SetCollage { index, collage });
            }
        }
        self.preview_dirty = true;
        self.sync_framing();
    }

    /// A value typed into the inspector (field 0 zoom, 1 x, 2 y, 3 angle,
    /// 4..=7 crop left, top, right, bottom). Unreadable text puts the old
    /// value back.
    pub(super) fn transform_typed(&mut self, field: i32, text: &str) {
        let Some(target) = self.transform_target() else {
            return;
        };
        let old = self.target_transform(target);
        let field = usize::try_from(field).ok();
        // The text the field already shows: nothing to do (no needless undo
        // step from the rounded display).
        if field.is_some_and(|f| editor_view::transform_fields(old)[f] == text.trim()) {
            self.sync_framing();
            return;
        }
        let new = field.and_then(|f| editor_view::transform_with_field(old, f, text));
        match new {
            Some(t) => self.apply_transform(target, t),
            None => self.sync_framing(),
        }
    }

    /// Reset: the free transform of every selected photo clip (or of the
    /// cell in cell mode) goes; fit, crop area and turn stay. One undo step.
    pub(super) fn reset_transform(&mut self) {
        if let Some(t @ TransformTarget::Cell { .. }) = self.transform_target() {
            self.apply_transform(t, Transform::IDENTITY);
            return;
        }
        let targets = self.targets();
        let entries: Vec<(usize, Transform)> = editor_view::photo_targets(&self.project, &targets)
            .into_iter()
            .filter(|&i| !self.project.clips[i].transform.is_identity())
            .map(|i| (i, Transform::IDENTITY))
            .collect();
        if entries.is_empty() {
            return;
        }
        self.apply(Command::SetTransform { entries });
        self.preview_dirty = true;
        self.sync_framing();
    }

    fn single_selected_photo(&self) -> Option<MediaId> {
        match self.targets().as_slice() {
            [i] => self.photo_of(*i),
            _ => None,
        }
    }

    /// The photo is in this computer's library catalogue (a project opened
    /// on another computer may use photos the library does not know); the
    /// crop area window needs the catalogue entry.
    fn in_library(&self, id: MediaId) -> bool {
        self.library.catalogue().get(id).is_ok()
    }

    fn open_retouch_for(&self, id: MediaId) {
        if !self.in_library(id) {
            return;
        }
        if let Some(open) = &self.open_retouch {
            open(id);
        }
    }

    fn open_crop_for(&self, id: MediaId) {
        if !self.in_library(id) {
            return;
        }
        if let Some(open) = &self.open_crop {
            open(id);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use clipforge_core::MediaId;

    use super::*;
    use crate::test_support::{TestEnv, env};
    use crate::ui::EditorState;

    /// Editor with `names` on the timeline and a hook recording opened ids.
    fn setup(
        env: &TestEnv,
        names: &[&str],
    ) -> (
        crate::editor_ui::EditorController,
        Vec<MediaId>,
        Rc<RefCell<Vec<MediaId>>>,
    ) {
        let ids = env.import(names, None);
        let c = env.editor();
        let opened = Rc::new(RefCell::new(Vec::new()));
        let o = Rc::clone(&opened);
        c.connect_open_crop(Rc::new(move |id| o.borrow_mut().push(id)));
        c.add_media_handle()(ids.clone());
        env.run_jobs();
        (c, ids, opened)
    }

    /// The test environment has no ffmpeg, so videos cannot be probed and
    /// added: turn clip `index` into a trimmed video clip instead.
    fn make_video(i: &mut crate::editor_ui::Inner, index: usize) {
        i.project.clips[index].source = ClipSource::Video {
            in_point: clipforge_core::Ticks::ZERO,
            out_point: clipforge_core::Ticks::from_seconds(2),
        };
    }

    fn state(env: &TestEnv) -> EditorState<'_> {
        env.window.global::<EditorState>()
    }

    #[test]
    fn clip_menu_offers_crop_for_a_single_photo() {
        let e = env();
        let (c, _, _) = setup(&e, &["photo_landscape.jpg"]);
        c.inner.borrow_mut().clip_context(0);
        assert!(state(&e).get_menu_clip_single_media());
        assert!(state(&e).get_menu_clip_can_crop());
    }

    #[test]
    fn clip_menu_shows_crop_disabled_for_a_video() {
        let e = env();
        let (c, _, _) = setup(&e, &["photo_landscape.jpg"]);
        make_video(&mut c.inner.borrow_mut(), 0);
        c.inner.borrow_mut().clip_context(0);
        assert!(state(&e).get_menu_clip_single_media());
        assert!(!state(&e).get_menu_clip_can_crop());
    }

    #[test]
    fn crop_is_disabled_for_a_photo_missing_from_the_library() {
        let e = env();
        let (c, _, opened) = setup(&e, &["photo_landscape.jpg"]);
        let mut i = c.inner.borrow_mut();
        let foreign = MediaId::new();
        let mut r = i.project.media.values().next().unwrap().clone();
        r.id = foreign;
        i.project.media.insert(foreign, r);
        i.project.clips[0].media = foreign;
        i.clip_context(0);
        assert!(state(&e).get_menu_clip_single_media());
        assert!(!state(&e).get_menu_clip_can_crop());
        let clips = i.project.clips.clone();
        i.selection.click(&clips, 0, false, false);
        i.sync_framing();
        assert!(!state(&e).get_can_crop_single());
        i.crop_selected_clip();
        i.crop_menu_clip();
        assert!(opened.borrow().is_empty());
    }

    #[test]
    fn clip_menu_hides_crop_for_collages_and_titles() {
        let e = env();
        let (c, ids, _) = setup(&e, &["photo_landscape.jpg"]);
        {
            let mut i = c.inner.borrow_mut();
            i.add_title(false);
            i.add_as_collage(&[ids[0], ids[0]]);
        }
        e.run_jobs();
        let kinds: Vec<bool> = c
            .inner
            .borrow()
            .project
            .clips
            .iter()
            .map(|c| matches!(c.source, ClipSource::Photo { .. }))
            .collect();
        assert!(kinds.len() >= 3, "photo, title and collage: {kinds:?}");
        assert_eq!(kinds.iter().filter(|p| **p).count(), 1, "one single photo");
        for (idx, photo) in kinds.iter().enumerate() {
            c.inner
                .borrow_mut()
                .clip_context(i32::try_from(idx).unwrap());
            assert_eq!(state(&e).get_menu_clip_single_media(), *photo, "clip {idx}");
            assert_eq!(state(&e).get_menu_clip_can_crop(), *photo, "clip {idx}");
        }
        c.inner.borrow_mut().clip_context(-1);
        assert!(!state(&e).get_menu_clip_single_media());
    }

    #[test]
    fn menu_crop_opens_the_clicked_clip_not_the_selection() {
        let e = env();
        let (c, ids, opened) = setup(&e, &["photo_landscape.jpg", "photo_portrait.png"]);
        let mut i = c.inner.borrow_mut();
        let clips = i.project.clips.clone();
        i.selection.click(&clips, 0, false, false);
        i.selection.click(&clips, 1, false, true);
        assert_eq!(i.selection.ids.len(), 2);
        i.clip_context(0);
        assert_eq!(i.selection.ids.len(), 2, "the selection is kept");
        i.crop_menu_clip();
        assert_eq!(*opened.borrow(), vec![ids[0]]);
    }

    #[test]
    fn inspector_crop_button_needs_exactly_one_photo() {
        let e = env();
        let (c, _, _) = setup(
            &e,
            &[
                "photo_landscape.jpg",
                "photo_portrait.png",
                "photo_square.tif",
            ],
        );
        let mut i = c.inner.borrow_mut();
        make_video(&mut i, 2);
        let clips = i.project.clips.clone();
        i.selection.clear();
        i.sync_framing();
        assert!(!state(&e).get_can_crop_single(), "nothing selected");
        i.selection.click(&clips, 0, false, false);
        i.sync_framing();
        assert!(state(&e).get_can_crop_single(), "one photo");
        i.selection.click(&clips, 1, false, true);
        i.sync_framing();
        assert!(!state(&e).get_can_crop_single(), "two photos");
        i.selection.click(&clips, 2, false, false);
        i.sync_framing();
        assert!(!state(&e).get_can_crop_single(), "a video");
    }

    #[test]
    fn inspector_crop_opens_the_selected_photo() {
        let e = env();
        let (c, ids, opened) = setup(&e, &["photo_landscape.jpg", "photo_portrait.png"]);
        let mut i = c.inner.borrow_mut();
        let clips = i.project.clips.clone();
        i.selection.click(&clips, 1, false, false);
        i.crop_selected_clip();
        assert_eq!(*opened.borrow(), vec![ids[1]]);
    }

    #[test]
    fn inspector_and_clip_menu_open_the_remove_objects_window() {
        let e = env();
        let (c, ids, _) = setup(
            &e,
            &[
                "photo_landscape.jpg",
                "photo_portrait.png",
                "photo_square.tif",
            ],
        );
        let opened = Rc::new(RefCell::new(Vec::new()));
        let o = Rc::clone(&opened);
        c.connect_open_retouch(Rc::new(move |id| o.borrow_mut().push(id)));
        let mut i = c.inner.borrow_mut();
        make_video(&mut i, 2);
        let clips = i.project.clips.clone();
        i.selection.clear();
        i.sync_framing();
        assert!(!state(&e).get_can_retouch_single(), "nothing selected");
        i.retouch_selected_clip();
        assert!(opened.borrow().is_empty());
        i.selection.click(&clips, 1, false, false);
        i.sync_framing();
        assert!(state(&e).get_can_retouch_single(), "one photo");
        i.retouch_selected_clip();
        assert_eq!(*opened.borrow(), vec![ids[1]]);
        i.selection.click(&clips, 0, false, true);
        i.sync_framing();
        assert!(!state(&e).get_can_retouch_single(), "two photos");
        i.selection.click(&clips, 2, false, false);
        i.sync_framing();
        assert!(!state(&e).get_can_retouch_single(), "a video");
        // The clip menu acts on the clicked clip, not the selection.
        i.clip_context(0);
        i.retouch_menu_clip();
        assert_eq!(*opened.borrow(), vec![ids[1], ids[0]]);
        i.clip_context(2);
        i.retouch_menu_clip();
        assert_eq!(opened.borrow().len(), 2, "a video clip does nothing");
    }

    #[test]
    fn fit_inside_stays_after_opening_the_crop_area() {
        let e = env();
        let (c, _, opened) = setup(&e, &["photo_landscape.jpg"]);
        let mut i = c.inner.borrow_mut();
        let clips = i.project.clips.clone();
        i.selection.click(&clips, 0, false, false);
        i.apply(clipforge_core::Command::SetFit {
            indices: vec![0],
            fit: clipforge_core::Fit::Contain,
        });
        i.crop_selected_clip();
        assert_eq!(opened.borrow().len(), 1);
        assert_eq!(i.project.clips[0].fit, clipforge_core::Fit::Contain);
    }

    fn tr(zoom: u32) -> Transform {
        Transform {
            zoom,
            ..Transform::IDENTITY
        }
    }

    #[test]
    fn values_need_exactly_one_photo() {
        let e = env();
        let (c, _, _) = setup(
            &e,
            &[
                "photo_landscape.jpg",
                "photo_portrait.png",
                "photo_square.tif",
            ],
        );
        let mut i = c.inner.borrow_mut();
        make_video(&mut i, 2);
        let clips = i.project.clips.clone();
        i.selection.clear();
        i.sync_framing();
        assert!(!state(&e).get_transform_available(), "nothing");
        i.selection.click(&clips, 0, false, false);
        i.sync_framing();
        assert!(state(&e).get_transform_available(), "one photo");
        i.selection.click(&clips, 1, false, true);
        i.sync_framing();
        assert!(!state(&e).get_transform_available(), "two photos");
        i.selection.click(&clips, 2, false, false);
        i.sync_framing();
        assert!(!state(&e).get_transform_available(), "a video");
    }

    #[test]
    fn typing_a_value_is_one_undo_step() {
        let e = env();
        let (c, _, _) = setup(&e, &["photo_landscape.jpg"]);
        let mut i = c.inner.borrow_mut();
        let clips = i.project.clips.clone();
        i.selection.click(&clips, 0, false, false);
        i.transform_typed(0, "150");
        assert_eq!(i.project.clips[0].transform.zoom, 15_000);
        assert_eq!(state(&e).get_transform_zoom_text(), "150");
        assert!(state(&e).get_can_reset_transform());
        i.undo();
        assert!(i.project.clips[0].transform.is_identity());
        i.redo();
        assert_eq!(i.project.clips[0].transform.zoom, 15_000);
    }

    #[test]
    fn unreadable_text_puts_the_old_value_back() {
        let e = env();
        let (c, _, _) = setup(&e, &["photo_landscape.jpg"]);
        let mut i = c.inner.borrow_mut();
        let clips = i.project.clips.clone();
        i.selection.click(&clips, 0, false, false);
        i.transform_typed(0, "150");
        state(&e).set_transform_zoom_text("abc".into());
        i.transform_typed(0, "abc");
        assert_eq!(i.project.clips[0].transform.zoom, 15_000);
        assert_eq!(state(&e).get_transform_zoom_text(), "150");
    }

    #[test]
    fn reset_clears_every_selected_photo_in_one_step() {
        let e = env();
        let (c, _, _) = setup(
            &e,
            &[
                "photo_landscape.jpg",
                "photo_portrait.png",
                "photo_square.tif",
            ],
        );
        let mut i = c.inner.borrow_mut();
        make_video(&mut i, 2);
        i.project.clips[0].transform = tr(20_000);
        i.project.clips[1].transform = tr(30_000);
        let clips = i.project.clips.clone();
        i.selection.select_all(&clips);
        i.sync_framing();
        assert!(state(&e).get_can_reset_transform());
        i.reset_transform();
        assert!(i.project.clips[0].transform.is_identity());
        assert!(i.project.clips[1].transform.is_identity());
        assert!(i.project.clips[2].transform.is_identity());
        assert!(!state(&e).get_can_reset_transform());
        i.undo();
        assert_eq!(i.project.clips[0].transform.zoom, 20_000);
        assert_eq!(i.project.clips[1].transform.zoom, 30_000);
    }

    #[test]
    fn reset_keeps_fit_and_crop() {
        let e = env();
        let (c, _, _) = setup(&e, &["photo_landscape.jpg"]);
        let mut i = c.inner.borrow_mut();
        let clips = i.project.clips.clone();
        i.selection.click(&clips, 0, false, false);
        i.apply(Command::SetFit {
            indices: vec![0],
            fit: clipforge_core::Fit::Contain,
        });
        let media = i.project.clips[0].media;
        let crop = i.project.media.get(&media).map(|m| m.crop);
        i.transform_typed(0, "200");
        i.reset_transform();
        assert!(i.project.clips[0].transform.is_identity());
        assert_eq!(i.project.clips[0].fit, clipforge_core::Fit::Contain);
        assert_eq!(i.project.media.get(&media).map(|m| m.crop), crop);
    }

    #[test]
    fn switching_fit_keeps_the_transform() {
        let e = env();
        let (c, _, _) = setup(&e, &["photo_landscape.jpg"]);
        let mut i = c.inner.borrow_mut();
        let clips = i.project.clips.clone();
        i.selection.click(&clips, 0, false, false);
        i.transform_typed(0, "150");
        for fit in [clipforge_core::Fit::Contain, clipforge_core::Fit::Cover] {
            i.apply(Command::SetFit {
                indices: vec![0],
                fit,
            });
            assert_eq!(i.project.clips[0].transform.zoom, 15_000);
        }
    }

    #[test]
    fn transform_mode_needs_a_target_and_ends_with_the_selection() {
        let e = env();
        let (c, _, _) = setup(
            &e,
            &[
                "photo_landscape.jpg",
                "photo_portrait.png",
                "photo_square.tif",
            ],
        );
        let mut i = c.inner.borrow_mut();
        make_video(&mut i, 2);
        let clips = i.project.clips.clone();
        i.selection.click(&clips, 0, false, false);
        i.set_transform_mode(true);
        assert!(i.transform_mode);
        assert!(state(&e).get_transform_mode());
        i.selection.click(&clips, 1, false, true);
        i.sync_timeline();
        assert!(!i.transform_mode, "two clips");
        assert!(!state(&e).get_transform_mode());
        i.selection.click(&clips, 2, false, false);
        i.sync_timeline();
        i.set_transform_mode(true);
        assert!(!i.transform_mode, "refused with a video");
    }

    #[test]
    fn starting_playback_leaves_transform_mode() {
        let e = env();
        let (c, _, _) = setup(&e, &["photo_landscape.jpg"]);
        let mut i = c.inner.borrow_mut();
        let clips = i.project.clips.clone();
        i.selection.click(&clips, 0, false, false);
        i.set_transform_mode(true);
        assert!(i.transform_mode);
        i.set_playing(true);
        assert!(!i.transform_mode);
        assert!(!state(&e).get_transform_mode());
    }

    #[test]
    fn retyping_the_shown_text_is_no_step() {
        let e = env();
        let (c, _, _) = setup(&e, &["photo_landscape.jpg"]);
        let mut i = c.inner.borrow_mut();
        let clips = i.project.clips.clone();
        i.selection.click(&clips, 0, false, false);
        i.project.clips[0].transform.x = 1_234;
        let can_undo = i.history.can_undo();
        i.transform_typed(1, "12.3");
        assert_eq!(i.project.clips[0].transform.x, 1_234);
        assert_eq!(i.history.can_undo(), can_undo);
    }

    #[test]
    fn a_new_project_leaves_transform_mode() {
        let e = env();
        let (c, _, _) = setup(&e, &["photo_landscape.jpg"]);
        let mut i = c.inner.borrow_mut();
        let clips = i.project.clips.clone();
        i.selection.click(&clips, 0, false, false);
        i.set_transform_mode(true);
        assert!(i.transform_mode);
        i.new_project();
        assert!(!i.transform_mode);
        assert!(!state(&e).get_transform_mode());
        assert!(!state(&e).get_transform_available());
    }

    #[test]
    fn transform_mode_ends_when_another_clip_is_selected() {
        let e = env();
        let (c, _, _) = setup(&e, &["photo_landscape.jpg", "photo_portrait.png"]);
        let mut i = c.inner.borrow_mut();
        i.project.clips[0].motion = clipforge_core::Motion::ZoomIn;
        let clips = i.project.clips.clone();
        i.selection.click(&clips, 0, false, false);
        i.set_transform_mode(true);
        assert_eq!(i.snapshot.clips[0].motion, clipforge_core::Motion::None);
        i.transform_pointer(0, 0.5, 0.5, false);
        i.transform_pointer(1, 0.55, 0.55, true);
        assert!(i.transform_drag.is_some());
        i.selection.click(&clips, 1, false, false);
        i.sync_timeline();
        assert!(!i.transform_mode, "other photo");
        assert!(i.transform_drag.is_none());
        assert_eq!(i.snapshot.clips[0].motion, clipforge_core::Motion::ZoomIn);
        assert!(!state(&e).get_transform_mode());
        // Deselecting leaves it as well.
        i.selection.click(&clips, 0, false, false);
        i.set_transform_mode(true);
        i.selection.clear();
        i.sync_timeline();
        assert!(!i.transform_mode, "nothing selected");
        assert!(i.transform_drag.is_none());
    }

    #[test]
    fn a_stale_flag_never_switches_the_mode_on() {
        let e = env();
        let (c, _, _) = setup(&e, &["photo_landscape.jpg"]);
        let mut i = c.inner.borrow_mut();
        i.selection.clear();
        i.transform_mode = true;
        i.sync_all();
        assert!(!i.transform_mode);
        assert!(!state(&e).get_transform_mode());
    }
}
