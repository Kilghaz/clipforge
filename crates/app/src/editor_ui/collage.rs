//! Editor actions for collages (docs/ux/decisions/collage-focus.md,
//! ADR-0015). Part of `editor_ui`; works on the same `Inner` state.

use clipforge_core::project::TitleBackground;
use clipforge_core::{
    Clip, ClipSource, Collage, CollageLayout, CollageSpacing, Command, Fit, MediaId, Quarter,
};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use super::Inner;
use crate::editor_view::{self, media_ref_for};
use crate::format;
use crate::ui::{CollageCellView, CollageLayoutView, EditorState, Strings};

/// The shape a collage's cells are drawn in: the monitor's frame (inspector)
/// or a timeline card of `width` px (#12).
#[derive(Clone, Copy)]
pub(super) enum CellShape {
    Frame,
    Card { width: f32 },
}

impl Inner {
    /// The one selected clip, if it is a collage.
    pub(super) fn selected_collage(&self) -> Option<usize> {
        match self.selection.indices(&self.project.clips).as_slice() {
            [i] if self.project.clips[*i].is_collage() => Some(*i),
            _ => None,
        }
    }

    /// The cells of a collage as the UI draws them: fractions of the frame
    /// with each cell's timeline thumbnail, cropped to the picture's crop area
    /// at the cell's on-screen `shape` and turned like the monitor does.
    pub(super) fn collage_cells(
        &mut self,
        collage: &Collage,
        shape: CellShape,
    ) -> Vec<CollageCellView> {
        let aspect = self.project.settings.aspect.ratio();
        let cells = editor_view::cell_fractions(collage.layout, collage.spacing, aspect);
        let mut out = Vec::with_capacity(cells.len());
        for (n, (cell, id)) in cells.iter().zip(&collage.slots).enumerate() {
            let framing = collage.framing_of(n);
            let media = self.project.media.get(id).cloned();
            let thumb = self.strip_thumb(*id);
            let aspect_of = match shape {
                CellShape::Frame => editor_view::frame_cell_aspect(cell.width, cell.height, aspect),
                CellShape::Card { width } => {
                    editor_view::card_cell_aspect(cell.width, cell.height, width)
                }
            };
            // The stored thumbnail already has the library's turn; the cell's
            // own turn and transform come on top, like the monitor draws them.
            let crop = thumb.as_ref().map_or_else(Default::default, |img| {
                let size = img.size();
                let rotate = media.as_ref().map_or(Quarter::None, |m| m.rotate);
                let c = editor_view::thumb_crop_transformed(
                    (size.width, size.height),
                    framing.turn,
                    self.project.crop_for(*id, rotate.plus(framing.turn)),
                    Fit::Cover,
                    aspect_of,
                    &framing.transform,
                );
                crate::ui::ThumbCrop {
                    x: c.x,
                    y: c.y,
                    width: c.width,
                    height: c.height,
                    clip_x: c.clip_x,
                    clip_y: c.clip_y,
                    clip_width: c.clip_width,
                    clip_height: c.clip_height,
                    angle: c.angle,
                }
            });
            #[allow(clippy::cast_possible_truncation)]
            out.push(CollageCellView {
                x: cell.x as f32,
                y: cell.y as f32,
                width: cell.width as f32,
                height: cell.height as f32,
                has_thumb: thumb.is_some(),
                thumb: thumb.unwrap_or_default(),
                is_video: media
                    .as_ref()
                    .is_some_and(|m| m.kind == clipforge_core::RefKind::Video),
                title: SharedString::from(media.map(|m| m.name).unwrap_or_default()),
                crop,
            });
        }
        out
    }

    /// The inspector's collage section and the menu states.
    pub(super) fn sync_collage(&mut self) {
        let selected = self.selected_collage();
        let indices = self.selection.indices(&self.project.clips);
        let can_make = editor_view::can_make_collage(&self.project, &indices);
        let shown = selected.map(|i| self.project.clips[i].id);
        let changed = shown != self.collage_shown;
        self.collage_shown = shown;
        let collage = selected.and_then(|i| self.project.clips[i].as_collage().cloned());
        let limit = selected.and_then(|i| self.project.collage_limit(&self.project.clips[i]));
        let (cells, layouts) = match &collage {
            Some(c) => {
                let aspect = self.project.settings.aspect.ratio();
                let layouts: Vec<CollageLayoutView> = CollageLayout::for_count(c.slots.len())
                    .into_iter()
                    .map(|l| CollageLayoutView {
                        cells: ModelRc::new(VecModel::from(
                            editor_view::cell_fractions(l, CollageSpacing::None, aspect)
                                .into_iter()
                                .map(|cell| {
                                    #[allow(clippy::cast_possible_truncation)]
                                    CollageCellView {
                                        x: cell.x as f32,
                                        y: cell.y as f32,
                                        width: cell.width as f32,
                                        height: cell.height as f32,
                                        ..Default::default()
                                    }
                                })
                                .collect::<Vec<_>>(),
                        )),
                        kind: i32::try_from(
                            CollageLayout::ALL.iter().position(|k| *k == l).unwrap_or(0),
                        )
                        .unwrap_or(0),
                    })
                    .collect();
                (self.collage_cells(c, CellShape::Frame), layouts)
            }
            None => (Vec::new(), Vec::new()),
        };
        let Some(w) = self.state() else { return };
        // The library's "Add to collage" needs a selected collage with room.
        w.global::<crate::ui::LibraryState>()
            .set_collage_room(collage.as_ref().map_or(-1, |c| {
                i32::try_from(clipforge_core::collage::MAX_SLOTS.saturating_sub(c.slots.len()))
                    .unwrap_or(0)
            }));
        let s = w.global::<EditorState>();
        s.set_can_make_collage(can_make);
        s.set_can_split_collage(selected.is_some());
        s.set_has_collage_target(collage.is_some());
        if changed {
            s.set_collage_picked(-1);
        }
        let Some(c) = collage else { return };
        s.set_collage_layouts(ModelRc::new(VecModel::from(layouts)));
        s.set_collage_layout_index(i32::try_from(c.layout.index()).unwrap_or(0));
        s.set_collage_cells(ModelRc::new(VecModel::from(cells)));
        let [r, g, b] = clipforge_render::title_rgb(c.background);
        s.set_collage_bg(slint::Color::from_rgb_u8(r, g, b));
        s.set_collage_spacing_index(i32::try_from(c.spacing.index()).unwrap_or(1));
        s.set_collage_background_index(i32::try_from(c.background.index()).unwrap_or(0));
        s.set_collage_limit_text(SharedString::from(
            limit.map(format::duration).unwrap_or_default(),
        ));
    }

    /// Applies an edit of the selected collage as one `SetCollage`.
    fn edit_collage(&mut self, edit: impl FnOnce(&Collage) -> Option<Collage>) {
        let Some(index) = self.selected_collage() else {
            return;
        };
        let Some(collage) = self.project.clips[index].as_collage().and_then(edit) else {
            return;
        };
        self.apply(Command::SetCollage { index, collage });
        self.preview_dirty = true;
    }

    pub(super) fn collage_layout_changed(&mut self, idx: i32) {
        let Ok(idx) = usize::try_from(idx) else {
            return;
        };
        self.edit_collage(|c| editor_view::with_layout(c, idx));
    }

    pub(super) fn collage_swap(&mut self, a: i32, b: i32) {
        let (Ok(a), Ok(b)) = (usize::try_from(a), usize::try_from(b)) else {
            return;
        };
        self.edit_collage(|c| editor_view::swap_cells(c, a, b));
    }

    /// A cell dragged onto another (fractions of the canvas): swap them.
    pub(super) fn collage_drop(&mut self, from: i32, fx: f32, fy: f32) {
        let aspect = self.project.settings.aspect.ratio();
        let Ok(from) = usize::try_from(from) else {
            return;
        };
        self.edit_collage(|c| {
            let cells = editor_view::cell_fractions(c.layout, c.spacing, aspect);
            let to = editor_view::cell_at(&cells, f64::from(fx), f64::from(fy))?;
            editor_view::swap_cells(c, from, to)
        });
    }

    pub(super) fn collage_spacing_changed(&mut self, idx: i32) {
        let spacing = CollageSpacing::from_index(usize::try_from(idx).unwrap_or(1));
        self.edit_collage(|c| {
            (c.spacing != spacing).then(|| Collage {
                spacing,
                ..c.clone()
            })
        });
    }

    pub(super) fn collage_background_changed(&mut self, idx: i32) {
        let background = TitleBackground::from_index(usize::try_from(idx).unwrap_or(0));
        self.edit_collage(|c| {
            (c.background != background).then(|| Collage {
                background,
                ..c.clone()
            })
        });
    }

    /// Cmd/Ctrl+G and the menus: the selected clips become one collage,
    /// which is then selected.
    pub(super) fn make_collage(&mut self) {
        let indices = self.selection.indices(&self.project.clips);
        let Some((command, id)) = editor_view::make_collage(&self.project, &indices) else {
            return;
        };
        self.apply(command);
        self.select_only(id);
    }

    /// Shift+Cmd/Ctrl+G, the menus and the inspector: the selected collage
    /// becomes one clip per picture, all selected.
    pub(super) fn split_collage(&mut self) {
        let Some(index) = self.selected_collage() else {
            return;
        };
        let Some(command) = editor_view::split_collage(&self.project, index) else {
            return;
        };
        let count = self.project.clips[index].media_ids().len();
        self.apply(command);
        self.selection.clear();
        let ids: Vec<_> = self.project.clips[index..index + count]
            .iter()
            .map(|c| c.id)
            .collect();
        self.selection.ids.extend(ids.iter().copied());
        self.selection.anchor = ids.first().copied();
        self.selection.focus = ids.first().copied();
        self.preview_dirty = true;
        self.sync_timeline();
    }

    fn select_only(&mut self, id: clipforge_core::ClipId) {
        self.selection.clear();
        self.selection.ids.insert(id);
        self.selection.anchor = Some(id);
        self.selection.focus = Some(id);
        self.preview_dirty = true;
        self.sync_timeline();
    }

    /// "Add collage" (timeline bar, Edit menu): an empty collage after the
    /// clip under the playhead, selected, to fill from the library.
    pub(super) fn add_empty_collage(&mut self) {
        self.leave_music();
        self.leave_texts();
        let at = editor_view::collage_insert_index(&self.project.clips, self.playhead);
        let clip = editor_view::empty_collage(&self.project);
        let id = clip.id;
        self.apply(Command::InsertClips {
            entries: vec![(at, clip)],
            media: Vec::new(),
        });
        self.select_only(id);
        if let Some(p) = clipforge_core::timeline::placements(&self.project.clips).get(at) {
            self.playhead = p.start;
        }
    }

    /// The remove button (or Delete) on a cell of the selected collage.
    pub(super) fn collage_remove(&mut self, cell: i32) {
        let Ok(cell) = usize::try_from(cell) else {
            return;
        };
        let project = self.project.clone();
        self.edit_collage(|c| editor_view::remove_cell(&project, c, cell));
    }

    /// Library items into the selected collage: before the cell at
    /// (`fx`, `fy`) of the inspector canvas, or at the end without a point
    /// (context menu "Add to collage").
    pub(super) fn add_to_selected_collage(&mut self, ids: &[MediaId], at: Option<(f32, f32)>) {
        let Some(index) = self.selected_collage() else {
            return;
        };
        let refs: Vec<clipforge_core::MediaRef> = {
            let cat = self.library.catalogue();
            ids.iter()
                .filter_map(|id| cat.get(*id).ok())
                .filter_map(|r| media_ref_for(&r))
                .collect()
        };
        let unreadable = ids.len() - refs.len();
        let cell = at.and_then(|(fx, fy)| {
            let c = self.project.clips[index].as_collage()?;
            let cells = editor_view::cell_fractions(
                c.layout,
                c.spacing,
                self.project.settings.aspect.ratio(),
            );
            editor_view::cell_at(&cells, f64::from(fx), f64::from(fy))
        });
        let (command, skipped) = editor_view::add_to_collage(&self.project, index, &refs, cell);
        if let Some(command) = command {
            self.apply(command);
            self.preview_dirty = true;
        }
        let left_out = skipped + unreadable;
        if left_out > 0 {
            let n = i32::try_from(left_out).unwrap_or(i32::MAX);
            self.status_text(|s: &Strings<'_>| {
                s.set_count(n);
                s.get_collage_left_out()
            });
        }
    }

    /// Library drag over the inspector's collage canvas: highlight it.
    pub(super) fn collage_drop_hover(&self, over: bool) {
        if let Some(w) = self.state() {
            w.global::<EditorState>().set_collage_drop_hover(over);
        }
    }

    /// Library "Add as collage": the items (photos and videos) become one
    /// collage at the end of the timeline.
    pub(super) fn add_as_collage(&mut self, ids: &[MediaId]) {
        let refs: Vec<clipforge_core::MediaRef> = {
            let cat = self.library.catalogue();
            ids.iter()
                .filter_map(|id| cat.get(*id).ok())
                .filter_map(|r| media_ref_for(&r))
                .filter(|r| r.kind != clipforge_core::RefKind::Audio)
                .collect()
        };
        let Some(clip) = editor_view::collage_clip(&self.project, &refs, &[]) else {
            self.status_text(|s: &Strings<'_>| s.get_collage_needs());
            return;
        };
        let id = clip.id;
        let at = self.project.clips.len();
        self.apply(Command::InsertClips {
            entries: vec![(at, clip)],
            media: refs,
        });
        self.select_only(id);
        if let Some(p) = clipforge_core::timeline::placements(&self.project.clips).get(at) {
            self.playhead = p.start;
        }
    }
}

/// What a timeline card of `clip` shows for a collage: its cells and
/// background (empty for other clips).
pub(super) fn collage_bg(clip: &Clip) -> slint::Color {
    match &clip.source {
        ClipSource::Collage { collage, .. } => {
            let [r, g, b] = clipforge_render::title_rgb(collage.background);
            slint::Color::from_rgb_u8(r, g, b)
        }
        _ => slint::Color::default(),
    }
}
