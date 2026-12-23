//! Editor actions for the text track and on-preview text editing
//! (docs/ux/decisions/m5b-text-track.md). Part of `editor_ui`.

use std::sync::Arc;
use std::time::Instant;

use clipforge_core::text::{FRAME_UNITS, TextAlign, TextId, TextItem, TextMotion, TextStyle};
use clipforge_core::timeline::total_duration;
use clipforge_core::{Command, Ticks};
use slint::{Color, ComponentHandle, SharedString};
use tracing::warn;

use super::Inner;
use crate::editor_view::{self, layout};
use crate::text_view::{self, LaneGesture, TextGesture};
use crate::ui::{EditorState, PreviewText, Strings, TextBlockView};

/// Undo group for typing a text (inspector field or inline editor).
const TEXT_TYPING_GROUP: u64 = 2;
/// Arrow-key nudge in frame units (0.5 %), Shift: 5 %.
const NUDGE: i32 = 50;
const NUDGE_LARGE: i32 = 500;

/// The eight text colours offered as swatches; must match
/// `Theme.text-colors` (checked by a test).
pub(crate) const TEXT_COLORS: [[u8; 3]; 8] = [
    [255, 255, 255],
    [20, 20, 22],
    [255, 214, 10],
    [255, 146, 48],
    [235, 64, 52],
    [255, 105, 180],
    [64, 156, 255],
    [52, 199, 89],
];
/// Opacity of the box behind a text.
const BOX_ALPHA: u8 = 170;

/// A preview or lane drag in progress. Texts are held by `TextId`, never by
/// position: the project can change underneath a drag (#11).
#[derive(Debug)]
pub(super) enum TextDrag {
    /// A drag on the text lane (pure state in `text_view`).
    Lane(text_view::LaneDrag),
    /// A drag on the preview: the texts as they were and as shown now.
    Preview {
        gesture: TextGesture,
        start: (f32, f32),
        originals: Vec<TextItem>,
        current: Vec<TextItem>,
        /// The pointer has moved past the drag threshold (a click with a
        /// little jitter changes nothing).
        live: bool,
    },
}

impl Inner {
    // ----- selection --------------------------------------------------------

    pub(super) fn selected_text_indices(&self) -> Vec<usize> {
        let mut v: Vec<usize> = self
            .text_selection
            .iter()
            .filter_map(|id| self.project.text_index(*id))
            .collect();
        v.sort_unstable();
        v
    }

    /// Selecting texts clears clips and music, and the other way round.
    pub(super) fn leave_texts(&mut self) {
        self.end_inline_edit();
        if !self.text_selection.is_empty() {
            self.text_selection.clear();
            self.history.seal();
        }
    }

    fn select_texts_only(&mut self) {
        self.leave_music();
        self.selection.clear();
    }

    /// Returns the text a Cmd/Ctrl press leaves selected for now and takes
    /// out on release if the pointer does not drag (Finder behaviour).
    fn select_text(&mut self, index: usize, shift: bool, toggle: bool) -> Option<TextId> {
        let id = self.project.texts.get(index).map(|t| t.id)?;
        self.select_texts_only();
        if shift {
            // A range in time order from the focused (or last picked) text,
            // as on the clips.
            let anchor = self
                .text_focus
                .or_else(|| self.text_selection.last().copied())
                .and_then(|a| self.project.text_index(a));
            self.text_selection = match anchor {
                Some(a) => text_view::time_range(&self.project.texts, a, index)
                    .into_iter()
                    .map(|i| self.project.texts[i].id)
                    .collect(),
                None => vec![id],
            };
            self.text_focus = Some(id);
        } else if toggle {
            return text_view::toggle_press(&mut self.text_selection, id);
        } else if !self.text_selection.contains(&id) {
            self.text_selection = vec![id];
        }
        None
    }

    // ----- adding and removing ---------------------------------------------

    /// Ctrl/Cmd+T, the toolbar button and the Edit menu: a text at the
    /// playhead, selected, with the inline editor open.
    pub(super) fn add_text(&mut self) {
        let placeholder = self
            .state()
            .map(|w| w.global::<Strings>().get_new_text().to_string())
            .unwrap_or_default();
        let item = text_view::new_text(
            &placeholder,
            self.new_text_time(),
            total_duration(&self.project.clips),
            &self.project.texts,
        );
        let item = text_view::on_clip(item, None, &self.project.clips, &self.project.texts);
        self.insert_text(item, true);
    }

    /// Where a text added "at the playhead" goes: at the end of the show
    /// (Home/End, snapping) that is the last clip.
    pub(super) fn new_text_time(&self) -> Ticks {
        let total = total_duration(&self.project.clips);
        match clipforge_core::timeline::placements(&self.project.clips).last() {
            Some(last) if self.playhead >= total => last.start,
            _ => self.playhead,
        }
    }

    /// Double-click on empty text lane space.
    pub(super) fn text_lane_double_clicked(&mut self, x: f32) {
        let boxes = layout(&self.project.clips, self.pps);
        let t = editor_view::time_at_x(&self.project.clips, &boxes, x);
        let placeholder = self
            .state()
            .map(|w| w.global::<Strings>().get_new_text().to_string())
            .unwrap_or_default();
        let item = text_view::new_text_at(&placeholder, t, &self.project.texts);
        let item = text_view::on_clip(item, None, &self.project.clips, &self.project.texts);
        self.insert_text(item, true);
    }

    pub(super) fn insert_text(&mut self, item: TextItem, edit: bool) {
        // An open inline editor belongs to another text: close it first, or
        // the next keys would still edit that one.
        self.end_inline_edit();
        let id = item.id;
        let start = item.start;
        self.apply(Command::InsertTexts {
            entries: vec![(self.project.texts.len(), item)],
        });
        self.select_texts_only();
        self.text_selection = vec![id];
        // Show the new text: move the playhead into it.
        if !self
            .project
            .texts
            .iter()
            .any(|t| t.id == id && t.visible_at(self.playhead))
        {
            self.playhead = start;
        }
        if edit {
            self.editing_text = Some(id);
        }
        self.preview_dirty = true;
        self.sync_all();
    }

    /// Delete with texts selected.
    pub(super) fn remove_selected_texts(&mut self) -> bool {
        let indices = self.selected_text_indices();
        if indices.is_empty() {
            return false;
        }
        self.end_inline_edit();
        self.text_selection.clear();
        self.apply(Command::RemoveTexts { indices });
        self.preview_dirty = true;
        true
    }

    // ----- copying the look -------------------------------------------------

    /// "Copy text style": the look of the focused selected text, else of
    /// the first selected one.
    pub(super) fn copy_text_style(&mut self) {
        let Some(text) = self
            .text_focus
            .filter(|id| self.text_selection.contains(id))
            .and_then(|id| self.project.text_index(id))
            .or_else(|| self.selected_text_indices().first().copied())
            .and_then(|i| self.project.texts.get(i))
        else {
            return;
        };
        self.copied_look = Some(text_view::TextLook::of(text));
        if let Some(w) = self.state() {
            w.global::<EditorState>().set_can_paste_text_style(true);
        }
    }

    /// "Paste text style": the copied look on every selected text (one undo
    /// step); wording, time and place stay.
    pub(super) fn paste_text_style(&mut self) {
        let Some(look) = &self.copied_look else {
            return;
        };
        let entries = look.entries(&self.project.texts, &self.selected_text_indices());
        if entries.is_empty() {
            return;
        }
        self.end_inline_edit();
        self.apply(Command::SetTexts { entries });
        self.preview_dirty = true;
        self.sync_all();
    }

    // ----- context menu -----------------------------------------------------

    /// Right-click on the text track: remembers where (for "Add text
    /// here"), selects an unselected text, and tells the menu which lane
    /// moves have room. `index` is -1 on empty space.
    pub(super) fn text_lane_context(&mut self, index: i32, x: f32, lane: i32) {
        self.end_inline_edit();
        let boxes = layout(&self.project.clips, self.pps);
        // Beside a clip, "Add text here" means that clip.
        let time = text_view::clip_near(&self.project.clips, &boxes, x)
            .unwrap_or_else(|| editor_view::time_at_x(&self.project.clips, &boxes, x))
            .max(Ticks::ZERO);
        let lane = u8::try_from(lane.max(0)).unwrap_or(0);
        self.text_menu_at = (time, lane);
        let target = usize::try_from(index)
            .ok()
            .filter(|i| *i < self.project.texts.len());
        if let Some(i) = target {
            let id = self.project.texts[i].id;
            if !self.text_selection.contains(&id) {
                self.select_text(i, false, false);
            }
            // The menu's "Copy text style" takes this one.
            self.text_focus = Some(id);
        }
        let moving: Vec<(usize, TextItem)> = self
            .selected_text_indices()
            .into_iter()
            .map(|i| (i, self.project.texts[i].clone()))
            .collect();
        let can = |d| target.is_some() && self.lane_shift(&moving, d).is_some();
        if let Some(w) = self.state() {
            let s = w.global::<EditorState>();
            s.set_menu_text_index(index);
            s.set_menu_can_lane_up(can(-1));
            s.set_menu_can_lane_down(can(1));
        }
        self.sync_all();
    }

    /// Context menu "Add text here": with the clip under or beside the
    /// right-click (its start and end), else at that time; in the lane under
    /// the pointer if it has room, else the first free lane.
    pub(super) fn text_lane_add_here(&mut self) {
        let (time, lane) = self.text_menu_at;
        let placeholder = self
            .state()
            .map(|w| w.global::<Strings>().get_new_text().to_string())
            .unwrap_or_default();
        let item = text_view::new_text_at(&placeholder, time, &self.project.texts);
        let item = text_view::on_clip(item, Some(lane), &self.project.clips, &self.project.texts);
        self.insert_text(item, true);
    }

    /// Context menu "Move to lane above / below" for the selected texts
    /// (one undo step; nothing happens without room).
    pub(super) fn text_lane_shift(&mut self, delta: i32) {
        let moving: Vec<(usize, TextItem)> = self
            .selected_text_indices()
            .into_iter()
            .map(|i| (i, self.project.texts[i].clone()))
            .collect();
        let Some(lanes) = self.lane_shift(&moving, delta) else {
            return;
        };
        let entries = moving
            .into_iter()
            .zip(lanes)
            .map(|((i, mut t), lane)| {
                t.lane = lane;
                (i, t)
            })
            .collect();
        self.apply(Command::SetTexts { entries });
        self.preview_dirty = true;
    }

    /// `shift_lanes` for the selection, refusing lanes beyond the reach
    /// rule (one lane below the last lane the other texts use).
    fn lane_shift(&self, moving: &[(usize, TextItem)], delta: i32) -> Option<Vec<u8>> {
        let ids: Vec<TextId> = moving.iter().map(|(_, t)| t.id).collect();
        let limit = text_view::reach_limit(&self.project.texts, &ids);
        text_view::shift_lanes(&self.project.texts, moving, delta)
            .filter(|lanes| lanes.iter().all(|l| *l <= limit))
    }

    // ----- lane gestures ----------------------------------------------------

    pub(super) fn text_lane_pressed(
        &mut self,
        index: i32,
        shift: bool,
        toggle: bool,
        code: i32,
        x: f32,
        row: f32,
    ) {
        let lane = text_view::lane_from_row(row);
        let Ok(index) = usize::try_from(index) else {
            return;
        };
        self.end_inline_edit();
        self.set_preview_focused(false);
        let deselect_on_release = self.select_text(index, shift, toggle);
        let ids: Vec<TextId> = self
            .selected_text_indices()
            .into_iter()
            .map(|i| self.project.texts[i].id)
            .collect();
        let mut drag = text_view::LaneDrag::new(
            &self.project.texts,
            &ids,
            LaneGesture::from_code(code),
            x,
            lane,
        );
        drag.deselect_on_release = deselect_on_release;
        self.text_drag = Some(TextDrag::Lane(drag));
        if let Some(t) = self.project.texts.get(index)
            && !t.visible_at(self.playhead)
        {
            self.playhead = t.start;
            self.preview_dirty = true;
        }
        self.sync_all();
    }

    pub(super) fn text_lane_dragged(&mut self, x: f32, row: f32, invert_snap: bool) {
        let lane = text_view::lane_from_row(row);
        let Some(TextDrag::Lane(mut drag)) = self.text_drag.take() else {
            return;
        };
        // An edge drag that crosses a row boundary is still in its lane.
        let same_lane = drag.gesture != LaneGesture::Move || lane == drag.press_lane;
        if !drag.live && same_lane && (x - drag.press_x).abs() < editor_view::DRAG_THRESHOLD {
            self.text_drag = Some(TextDrag::Lane(drag));
            return;
        }
        drag.live = true;
        let snap = self.snapping != invert_snap;
        let clips = self.display_clips();
        let boxes = self.display_boxes();
        let raw_dt = editor_view::time_at_x(&clips, &boxes, x)
            - editor_view::time_at_x(&clips, &boxes, drag.press_x);
        let edges = text_view::clip_edges(&clips);
        let s = text_view::snap_lane_dt(
            &drag.originals,
            drag.gesture,
            raw_dt,
            &edges,
            self.pps,
            self.project.settings.frame_rate,
            snap,
        );
        drag.step(&self.project.texts, s.dt, lane);
        // The guide shows only when the clamped edge really sits on the clip edge.
        let guide = s
            .edge
            .filter(|e| text_view::guide_holds(&drag.current, drag.gesture, *e))
            .map(|e| editor_view::x_at_time(&clips, &boxes, e));
        drop(clips);
        self.show_snap_guide(guide);
        self.text_drag = Some(TextDrag::Lane(drag));
        self.preview_dirty = true;
        self.refresh_texts();
    }

    // ----- preview gestures -------------------------------------------------

    pub(super) fn preview_text_pressed(&mut self, index: i32, code: i32, nx: f32, ny: f32) {
        self.set_preview_focused(true);
        let Ok(index) = usize::try_from(index) else {
            return;
        };
        if self.editing_text.is_some() {
            self.end_inline_edit();
        }
        // Handles act on the selection; a press on a text selects it.
        if code == 0 {
            let _ = self.select_text(index, false, false);
        }
        let originals: Vec<TextItem> = self
            .selected_text_indices()
            .into_iter()
            .map(|i| self.project.texts[i].clone())
            .collect();
        self.text_drag = Some(TextDrag::Preview {
            gesture: TextGesture::from_code(code),
            start: (nx, ny),
            current: originals.clone(),
            originals,
            live: false,
        });
        self.sync_all();
    }

    pub(super) fn preview_text_dragged(&mut self, nx: f32, ny: f32) {
        let aspect = self.frame_aspect();
        // Taken out while computing (snapping needs `self`), put back below.
        let Some(TextDrag::Preview {
            gesture,
            start,
            originals,
            current: _,
            live,
        }) = self.text_drag.take()
        else {
            return;
        };
        let mut current: Vec<TextItem> = originals
            .iter()
            .map(|t| text_view::apply_gesture(t, gesture, start, (nx, ny), aspect).0)
            .collect();
        // Moving snaps the first dragged text (centre to the frame centre or
        // another text, edges to the safe margin); the others keep formation.
        let mut guides = text_view::Guides::default();
        if gesture == TextGesture::Move
            && let Some(primary) = current.first()
        {
            let frame =
                clipforge_render::RenderQuality::Preview.frame_size(self.project.settings.aspect);
            let b = self.measure().hit_box(primary, frame);
            #[allow(clippy::cast_possible_truncation)]
            let half = (
                (b.width / 2.0 / f64::from(frame.0) * f64::from(FRAME_UNITS)) as i32,
                (b.height / 2.0 / f64::from(frame.1) * f64::from(FRAME_UNITS)) as i32,
            );
            let others: Vec<(i32, i32)> = self
                .project
                .texts
                .iter()
                .filter(|t| !current.iter().any(|c| c.id == t.id) && t.visible_at(self.playhead))
                .map(|t| (t.x, t.y))
                .collect();
            let (dx, dy, g) = text_view::snap(primary, half, &others);
            for t in &mut current {
                t.x += dx;
                t.y += dy;
            }
            guides = g;
        }
        self.text_drag = Some(TextDrag::Preview {
            gesture,
            start,
            originals,
            current,
            live,
        });
        self.show_guides(guides);
        self.preview_dirty = true;
        self.refresh_texts();
    }

    /// Release on the lane or the preview: one undo step for the gesture.
    pub(super) fn text_released(&mut self) {
        let Some(drag) = self.text_drag.take() else {
            return;
        };
        self.show_guides(text_view::Guides::default());
        self.show_snap_guide(None);
        if let TextDrag::Lane(d) = &drag
            && let Some(id) = d.release_deselects()
        {
            // A Cmd/Ctrl click that did not drag takes the text out again.
            self.text_selection.retain(|s| *s != id);
            self.sync_all();
        }
        let (originals, current) = match drag {
            TextDrag::Lane(d) => (d.originals, d.current),
            TextDrag::Preview {
                originals, current, ..
            } => (originals, current),
        };
        let changed = text_view::changes_by_id(&self.project.texts, &originals, &current);
        if changed.is_empty() {
            self.refresh_texts();
            return;
        }
        self.apply(Command::SetTexts { entries: changed });
        self.preview_dirty = true;
    }

    #[allow(clippy::cast_precision_loss)]
    fn show_guides(&self, g: text_view::Guides) {
        if let Some(w) = self.state() {
            let s = w.global::<EditorState>();
            let frac = |v: Option<i32>| v.map_or(-1.0, |v| v as f32 / FRAME_UNITS as f32);
            s.set_guide_x(frac(g.x));
            s.set_guide_y(frac(g.y));
        }
    }

    // ----- keyboard on the text lane ---------------------------------------

    /// Tab reached the text lane: focus the first selected text, else the
    /// first one in time.
    pub(super) fn text_lane_focus_entered(&mut self) {
        self.set_preview_focused(false);
        let texts = &self.project.texts;
        let from_selection = self.selected_text_indices().first().copied();
        let focus = from_selection.or_else(|| text_view::text_nav(texts, None, true));
        self.text_focus = focus.map(|i| texts[i].id);
        self.sync_texts();
    }

    /// ←/→ on the focused lane: the previous / next text; the playhead
    /// follows so it shows on the preview.
    pub(super) fn text_lane_navigate(&mut self, forward: bool, mode: i32) {
        let focus = self.text_focus.and_then(|id| self.project.text_index(id));
        let Some(next) = text_view::text_nav(&self.project.texts, focus, forward) else {
            return;
        };
        match mode {
            1 => {
                self.select_text(next, true, false);
            }
            2 => {}
            _ => {
                self.select_text(next, false, false);
            }
        }
        if mode == 0 {
            self.text_selection = vec![self.project.texts[next].id];
        }
        self.set_preview_focused(false);
        let t = &self.project.texts[next];
        self.text_focus = Some(t.id);
        if !t.visible_at(self.playhead) {
            self.playhead = t.start;
            self.preview_dirty = true;
        }
        self.sync_all();
    }

    /// Alt+←/→ on the lane: the selected texts move in time (whole frames).
    pub(super) fn text_shift_time(&mut self, frames: i32) {
        let indices = self.selected_text_indices();
        if indices.is_empty() {
            return;
        }
        let delta = self.project.settings.frame_rate.frame_duration() * i64::from(frames);
        let entries = text_view::moved_in_time(&self.project.texts, &indices, delta);
        if entries.iter().all(|(i, t)| *t == self.project.texts[*i]) {
            return;
        }
        self.apply(Command::SetTexts { entries });
        self.preview_dirty = true;
    }

    /// Ctrl/Cmd+A on the lane: every text.
    pub(super) fn text_select_all(&mut self) {
        self.select_texts_only();
        self.text_selection = self.project.texts.iter().map(|t| t.id).collect();
        self.sync_all();
    }

    /// Whether arrows nudge texts in the frame (the preview has the keys).
    pub(super) fn set_preview_focused(&self, on: bool) {
        if let Some(w) = self.state() {
            w.global::<EditorState>().set_preview_focused(on);
        }
    }

    /// Enter / Space on the focused lane: select the focused text; Enter on
    /// a text that is already the only selection edits it in place.
    pub(super) fn text_lane_activate(&mut self) {
        let Some(index) = self.text_focus.and_then(|id| self.project.text_index(id)) else {
            return;
        };
        if self.selected_text_indices() == [index] {
            self.begin_inline_edit(i32::try_from(index).unwrap_or(-1));
            return;
        }
        self.select_text(index, false, false);
        if let Some(t) = self.project.texts.get(index)
            && !t.visible_at(self.playhead)
        {
            self.playhead = t.start;
            self.preview_dirty = true;
        }
        self.sync_all();
    }

    /// Escape during a drag: back to where it started.
    pub(super) fn cancel_text_drag(&mut self) -> bool {
        if self.text_drag.take().is_none() {
            return false;
        }
        self.show_guides(text_view::Guides::default());
        self.show_snap_guide(None);
        self.preview_dirty = true;
        self.refresh_texts();
        true
    }

    /// A press on empty preview space.
    pub(super) fn preview_background_pressed(&mut self) {
        if self.editing_text.is_some() || !self.text_selection.is_empty() {
            self.leave_texts();
            self.preview_dirty = true;
            self.sync_all();
        }
    }

    pub(super) fn text_nudge(&mut self, dx: i32, dy: i32, large: bool) {
        let step = if large { NUDGE_LARGE } else { NUDGE };
        let entries: Vec<(usize, TextItem)> = self
            .selected_text_indices()
            .into_iter()
            .map(|i| {
                (
                    i,
                    text_view::nudge(&self.project.texts[i], dx * step, dy * step),
                )
            })
            .collect();
        if entries.is_empty() {
            return;
        }
        self.apply(Command::SetTexts { entries });
        self.preview_dirty = true;
    }

    // ----- inline editing ---------------------------------------------------

    pub(super) fn begin_inline_edit(&mut self, index: i32) {
        let Some(id) = usize::try_from(index)
            .ok()
            .and_then(|i| self.project.texts.get(i))
            .map(|t| t.id)
        else {
            return;
        };
        self.select_texts_only();
        self.text_selection = vec![id];
        self.editing_text = Some(id);
        self.preview_dirty = true;
        self.sync_all();
    }

    /// Enter with a single text selected.
    pub(super) fn edit_selected_text(&mut self) {
        if let [i] = self.selected_text_indices()[..] {
            self.begin_inline_edit(i32::try_from(i).unwrap_or(-1));
        }
    }

    pub(super) fn end_inline_edit(&mut self) {
        if self.editing_text.take().is_some() {
            self.history.seal();
            self.preview_dirty = true;
            if let Some(w) = self.state() {
                w.global::<EditorState>().set_editing_index(-1);
            }
            self.refresh_texts();
        }
    }

    /// Typing in the inline editor or the inspector field: all selected
    /// texts get the new content; one undo step per typing session.
    pub(super) fn text_typed(&mut self, content: &str) {
        let entries: Vec<(usize, TextItem)> = self
            .selected_text_indices()
            .into_iter()
            .map(|i| {
                (
                    i,
                    TextItem {
                        text: content.to_owned(),
                        ..self.project.texts[i].clone()
                    },
                )
            })
            .collect();
        if entries.is_empty() {
            return;
        }
        match self.history.apply_merging(
            &mut self.project,
            Command::SetTexts { entries },
            TEXT_TYPING_GROUP,
        ) {
            Ok(()) => {
                self.dirty_since.get_or_insert_with(Instant::now);
                self.preview_dirty = true;
                self.sync_all();
            }
            Err(e) => warn!(error = %e, "text rejected"),
        }
    }

    pub(super) fn text_typing_done(&mut self) {
        self.history.seal();
    }

    // ----- inspector --------------------------------------------------------

    /// Applies `f` to every selected text as one undo step.
    fn edit_texts(&mut self, f: impl Fn(&mut TextItem)) {
        let entries: Vec<(usize, TextItem)> = self
            .selected_text_indices()
            .into_iter()
            .map(|i| {
                let mut t = self.project.texts[i].clone();
                f(&mut t);
                (i, t)
            })
            .filter(|(i, t)| *t != self.project.texts[*i])
            .collect();
        if entries.is_empty() {
            return;
        }
        self.apply(Command::SetTexts { entries });
        self.preview_dirty = true;
    }

    pub(super) fn text_font(&mut self, family: &str) {
        let family = family.trim();
        if family.is_empty() {
            return;
        }
        self.edit_texts(|t| t.style.font = family.to_owned());
    }

    /// Typing in the font picker: families containing the query, those
    /// starting with it first; everything when the query is empty.
    pub(super) fn text_font_search(&self, query: &str) {
        let matches = text_view::font_matches(self.measure().families(), query);
        if let Some(w) = self.state() {
            let rows: Vec<SharedString> = matches.into_iter().map(SharedString::from).collect();
            w.global::<EditorState>()
                .set_font_matches(slint::ModelRc::new(slint::VecModel::from(rows)));
        }
    }

    pub(super) fn text_points(&mut self, points: i32) {
        let points = u16::try_from(points.clamp(
            i32::from(TextStyle::MIN_POINTS),
            i32::from(TextStyle::MAX_POINTS),
        ))
        .unwrap_or(TextStyle::DEFAULT_POINTS);
        self.edit_texts(|t| t.style.points = points);
    }

    pub(super) fn text_underline(&mut self, on: bool) {
        self.edit_texts(|t| t.style.underline = on);
    }

    pub(super) fn text_bold(&mut self, on: bool) {
        self.edit_texts(|t| t.style.bold = on);
    }

    pub(super) fn text_italic(&mut self, on: bool) {
        self.edit_texts(|t| t.style.italic = on);
    }

    pub(super) fn text_align(&mut self, index: i32) {
        let align = TextAlign::from_index(usize::try_from(index).unwrap_or(1));
        self.edit_texts(|t| t.style.align = align);
    }

    pub(super) fn text_color(&mut self, index: i32) {
        let Some([r, g, b]) = usize::try_from(index)
            .ok()
            .and_then(|i| TEXT_COLORS.get(i).copied())
        else {
            return;
        };
        self.edit_texts(|t| t.style.color = [r, g, b, 255]);
    }

    pub(super) fn text_box(&mut self, on: bool) {
        self.edit_texts(|t| {
            t.style.background = on.then_some([0, 0, 0, BOX_ALPHA]);
            // A box replaces the shadow.
            if on {
                t.style.shadow = false;
            }
        });
    }

    pub(super) fn text_box_color(&mut self, index: i32) {
        let Some([r, g, b]) = usize::try_from(index)
            .ok()
            .and_then(|i| TEXT_COLORS.get(i).copied())
        else {
            return;
        };
        self.edit_texts(|t| t.style.background = Some([r, g, b, BOX_ALPHA]));
    }

    pub(super) fn text_shadow(&mut self, on: bool) {
        self.edit_texts(|t| t.style.shadow = on);
    }

    pub(super) fn text_duration(&mut self, duration: Ticks) {
        let d = duration.max(TextItem::MIN_DURATION);
        self.edit_texts(|t| t.duration = d);
    }

    pub(super) fn text_enter(&mut self, index: i32, secs: f32) {
        let kind = TextMotion::from_index(usize::try_from(index).unwrap_or(0));
        let duration = super::durations::exact(secs);
        self.edit_texts(|t| {
            t.enter.kind = kind;
            t.enter.duration = duration;
        });
    }

    pub(super) fn text_exit(&mut self, index: i32, secs: f32) {
        let kind = TextMotion::from_index(usize::try_from(index).unwrap_or(0));
        let duration = super::durations::exact(secs);
        self.edit_texts(|t| {
            t.exit.kind = kind;
            t.exit.duration = duration;
        });
    }

    /// A typed start time: the selected texts move there together (the
    /// first one to the time, the others by the same amount), each into a
    /// free lane if its own is taken. Unreadable input puts the old value back.
    pub(super) fn text_start_typed(&mut self, text: &str) {
        let indices = self.selected_text_indices();
        let (Some(start), Some(&first)) = (crate::format::parse_time(text), indices.first()) else {
            self.sync_texts();
            return;
        };
        let delta = start - self.project.texts[first].start;
        if delta == Ticks::ZERO {
            self.sync_texts();
            return;
        }
        let entries = text_view::moved_in_time(&self.project.texts, &indices, delta);
        if entries.is_empty() {
            self.sync_texts();
            return;
        }
        self.apply(Command::SetTexts { entries });
        self.preview_dirty = true;
    }

    /// The animation duration fields: every text keeps its own animation.
    pub(super) fn text_enter_duration(&mut self, duration: Ticks) {
        self.edit_texts(|t| t.enter.duration = duration);
    }

    pub(super) fn text_exit_duration(&mut self, duration: Ticks) {
        self.edit_texts(|t| t.exit.duration = duration);
    }

    // ----- display ----------------------------------------------------------

    /// Texts as shown: the project's, with a drag in progress applied.
    pub(super) fn display_texts(&self) -> Vec<TextItem> {
        let texts = &self.project.texts;
        match &self.text_drag {
            Some(TextDrag::Lane(d)) => text_view::overlay_by_id(texts, &d.current),
            Some(TextDrag::Preview { current, .. }) => text_view::overlay_by_id(texts, current),
            None => texts.clone(),
        }
    }

    fn measure(&self) -> &clipforge_render::text::TextRenderer {
        self.text_measure
            .get_or_init(clipforge_render::text::TextRenderer::new)
    }

    fn frame_aspect(&self) -> f32 {
        #[allow(clippy::cast_possible_truncation)]
        let a = self.project.settings.aspect.ratio() as f32;
        a
    }

    /// The project the preview renders: drag overrides applied, the text
    /// being edited in place hidden (the inline editor shows it).
    pub(super) fn preview_project(&self) -> clipforge_core::Project {
        let mut p = self.project.clone();
        p.texts = self.display_texts();
        if let Some(id) = self.editing_text {
            p.texts.retain(|t| t.id != id);
        }
        self.apply_transform_preview(&mut p);
        p
    }

    /// Lane, overlay and snapshot after a live change (no command).
    pub(super) fn refresh_texts(&mut self) {
        self.snapshot = Arc::new(self.preview_project());
        self.sync_texts();
    }

    /// Text lane, preview overlay and Text inspector.
    pub(super) fn sync_texts(&self) {
        self.sync_gallery();
        let Some(w) = self.state() else { return };
        let s = w.global::<EditorState>();
        let texts = self.display_texts();
        let clips = self.display_clips();
        let boxes = self.display_boxes();
        let (blocks, rows) = text_view::text_blocks(&texts, &clips, &boxes);
        // While a lane drag is live the rows do not jump: no row closes
        // under the pointer and at most one extra shows below.
        let rows = match &self.text_drag {
            Some(TextDrag::Lane(d)) if d.live => d.rows(&self.project.texts),
            _ => rows,
        };
        let selected = |i: usize| {
            texts
                .get(i)
                .is_some_and(|t| self.text_selection.contains(&t.id))
        };
        let lane: Vec<TextBlockView> = blocks
            .iter()
            .map(|b| TextBlockView {
                index: i32::try_from(b.index).unwrap_or(-1),
                x: b.x,
                width: b.width,
                row: i32::try_from(b.row).unwrap_or(0),
                title: SharedString::from(b.title.as_str()),
                selected: selected(b.index),
                focused: texts
                    .get(b.index)
                    .is_some_and(|t| self.text_focus == Some(t.id)),
                drop_target: self.gallery.drop_targets.contains(&b.index),
            })
            .collect();
        super::update_rows(&self.text_blocks_model, lane);
        s.set_text_rows(i32::try_from(rows).unwrap_or(1));
        s.set_frame_aspect(self.frame_aspect());

        // Boxes of the texts visible at the playhead, as picture fractions.
        let frame =
            clipforge_render::RenderQuality::Preview.frame_size(self.project.settings.aspect);
        let (fw, fh) = (f64::from(frame.0), f64::from(frame.1));
        // Drawing order: lower lanes first, so the top lane's box lies on
        // top for clicks as it does in the picture.
        let mut order: Vec<(usize, &TextItem)> = texts
            .iter()
            .enumerate()
            .filter(|(_, t)| t.visible_at(self.playhead))
            .collect();
        order.sort_by_key(|(_, t)| std::cmp::Reverse(t.lane));
        let visible: Vec<PreviewText> = order
            .into_iter()
            .map(|(i, t)| {
                let b = self.measure().hit_box(t, frame);
                #[allow(clippy::cast_possible_truncation)]
                PreviewText {
                    index: i32::try_from(i).unwrap_or(-1),
                    x: (b.x / fw) as f32,
                    y: (b.y / fh) as f32,
                    width: (b.width / fw) as f32,
                    height: (b.height / fh) as f32,
                    selected: self.text_selection.contains(&t.id),
                }
            })
            .collect();
        super::update_rows(&self.preview_texts_model, visible);

        // Inline editor.
        let editing = self
            .editing_text
            .and_then(|id| texts.iter().position(|t| t.id == id));
        s.set_editing_index(editing.map_or(-1, |i| i32::try_from(i).unwrap_or(-1)));
        if let Some(t) = editing.and_then(|i| texts.get(i)) {
            let [r, g, b, a] = t.style.color;
            s.set_editing_text(SharedString::from(t.text.as_str()));
            s.set_editing_family(t.style.font.as_str().into());
            s.set_editing_size(f32::from(t.style.points) / f32::from(TextStyle::REFERENCE_LINES));
            s.set_editing_color(Color::from_argb_u8(a, r, g, b));
            s.set_editing_bold(t.style.bold);
            s.set_editing_italic(t.style.italic);
            s.set_editing_align(i32::try_from(t.style.align.index()).unwrap_or(1));
            // The inline editor imitates the shadow and the box.
            s.set_editing_shadow(t.style.shadow);
            s.set_editing_box(t.style.background.is_some());
            if let Some([r, g, b, a]) = t.style.background {
                s.set_editing_box_color(Color::from_argb_u8(a, r, g, b));
            }
        }

        // Inspector: the first selected text's values.
        let sel = self.selected_text_indices();
        s.set_text_selected_count(i32::try_from(sel.len()).unwrap_or(0));
        if let Some(first) = sel.first().and_then(|&i| texts.get(i)) {
            let mixed = sel.iter().any(|&i| texts[i].text != first.text);
            let content = if mixed { "" } else { first.text.as_str() };
            if s.get_text_content() != content {
                s.set_text_content(content.into());
            }
            s.set_text_mixed(mixed);
            let st = &first.style;
            s.set_text_font(st.font.as_str().into());
            s.set_text_points(i32::from(st.points));
            s.set_text_underline(st.underline);
            s.set_text_bold(st.bold);
            s.set_text_italic(st.italic);
            s.set_text_align_index(i32::try_from(st.align.index()).unwrap_or(1));
            let colour_index = |rgb: [u8; 3]| {
                TEXT_COLORS
                    .iter()
                    .position(|c| *c == rgb)
                    .map_or(-1, |i| i32::try_from(i).unwrap_or(-1))
            };
            s.set_text_color_index(colour_index([st.color[0], st.color[1], st.color[2]]));
            s.set_text_box(st.background.is_some());
            s.set_text_box_color_index(
                st.background
                    .map_or(1, |b| colour_index([b[0], b[1], b[2]])),
            );
            s.set_text_shadow(st.shadow);
            #[allow(clippy::cast_possible_truncation)]
            {
                s.set_text_duration(first.duration.as_seconds_f64() as f32);
                s.set_text_start_text(crate::format::time_field(first.start).into());
                s.set_text_enter_index(i32::try_from(first.enter.kind.index()).unwrap_or(1));
                s.set_text_enter_seconds(first.enter.duration.as_seconds_f64() as f32);
                s.set_text_exit_index(i32::try_from(first.exit.kind.index()).unwrap_or(1));
                s.set_text_exit_seconds(first.exit.duration.as_seconds_f64() as f32);
            }
        }
    }

    /// Ids of all texts (after undo some may be gone).
    pub(super) fn retain_text_selection(&mut self) {
        // The project changed underneath the drag (apply, undo, redo): it
        // ends, and the release that follows changes nothing (#11).
        if self.text_drag.take().is_some() {
            self.show_guides(text_view::Guides::default());
            self.show_snap_guide(None);
        }
        let ids: Vec<TextId> = self.project.texts.iter().map(|t| t.id).collect();
        self.text_selection.retain(|id| ids.contains(id));
        if self.editing_text.is_some_and(|id| !ids.contains(&id)) {
            self.editing_text = None;
        }
        if self.text_focus.is_some_and(|id| !ids.contains(&id)) {
            self.text_focus = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_colours_match_the_theme() {
        let theme = include_str!("../../ui/theme.slint");
        let key = "out property <[color]> text-colors: [";
        let at = theme.find(key).unwrap_or_else(|| panic!("{key} missing")) + key.len();
        let list = &theme[at..at + theme[at..].find(']').unwrap()];
        let parsed: Vec<[u8; 3]> = list
            .split(',')
            .map(|c| {
                let hex = c.trim().trim_start_matches('#');
                [0, 2, 4].map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
            })
            .collect();
        assert_eq!(parsed, TEXT_COLORS.to_vec());
    }

    fn s(n: i64) -> Ticks {
        Ticks::from_seconds(n)
    }

    /// Photos of 4, 6 and 5 s, back to back.
    fn photos(i: &mut Inner) {
        use clipforge_core::project::{MediaRef, RefKind};
        use clipforge_core::{Clip, MediaId};
        let mut entries = Vec::new();
        let mut media = Vec::new();
        for (k, secs) in [4, 6, 5].into_iter().enumerate() {
            let id = MediaId::new();
            media.push(MediaRef::new(id, RefKind::Photo, "/p"));
            entries.push((k, Clip::photo(id, s(secs))));
        }
        i.apply(Command::InsertClips { entries, media });
    }

    #[test]
    fn a_new_text_starts_and_ends_with_the_clip_it_is_put_on() {
        let env = crate::test_support::env();
        let c = env.editor();
        let mut i = c.inner.borrow_mut();
        photos(&mut i);
        let span = |i: &Inner| {
            let t = i.project.texts.last().unwrap();
            (t.start, t.end(), t.lane)
        };
        i.playhead = s(7);
        i.add_text();
        assert_eq!(span(&i), (s(4), s(10), 0), "Cmd/Ctrl+T");
        assert_eq!(i.playhead, s(7), "the playhead stays");
        #[allow(clippy::cast_precision_loss)]
        let x = i.pps * 12.0;
        i.text_lane_double_clicked(x);
        assert_eq!(span(&i), (s(10), s(15), 0), "double-click");
        i.text_menu_at = (s(5), 1);
        i.text_lane_add_here();
        assert_eq!(span(&i), (s(4), s(10), 1), "Add text here");
        // Past the last clip: beside it that clip is meant, further off
        // the text keeps its own length.
        #[allow(clippy::cast_precision_loss)]
        let end = i.pps * 15.0;
        i.text_lane_context(-1, end + 20.0, 0);
        i.text_lane_add_here();
        assert_eq!((span(&i).0, span(&i).1), (s(10), s(15)), "beside a clip");
        i.undo();
        i.text_lane_context(-1, end + 200.0, 0);
        i.text_lane_add_here();
        assert_eq!((span(&i).0, span(&i).1), (s(15), s(19)), "no clip near");
        i.undo();
        i.playhead = s(1);
        i.gallery_activate(0);
        assert_eq!(span(&i), (s(0), s(4), 0), "a gallery block");
        // The end of the show, reached by snapping, is the last clip's.
        i.snapping = true;
        let end = i.pps * 15.0 - 5.0;
        i.scrub(end, false);
        assert_eq!(i.playhead, s(15));
        assert!(i.shown_time() < s(15), "the last frame, not black");
        i.add_text();
        let t = i.project.texts.last().unwrap();
        assert_eq!((t.start, t.end()), (s(10), s(15)), "at the end");
    }

    #[test]
    fn a_text_style_is_copied_onto_the_selected_texts() {
        let env = crate::test_support::env();
        let c = env.editor();
        let mut i = c.inner.borrow_mut();
        let mut styled = TextItem::new("A", s(0), s(2));
        styled.style.points = 120;
        styled.style.italic = true;
        styled.enter.kind = TextMotion::Pop;
        let mut b = TextItem::new("B", s(3), s(2));
        b.y = 8_000;
        let d = TextItem::new("C", s(6), s(2));
        let ids = [styled.id, b.id, d.id];
        i.apply(Command::InsertTexts {
            entries: vec![(0, styled.clone()), (1, b.clone()), (2, d.clone())],
        });
        i.text_selection = vec![ids[1]];
        i.paste_text_style();
        assert_eq!(i.project.texts[1].style, b.style, "nothing copied yet");
        i.text_selection = vec![ids[0]];
        i.copy_text_style();
        i.text_selection = vec![ids[1], ids[2]];
        i.paste_text_style();
        for (k, before) in [(1, &b), (2, &d)] {
            let t = &i.project.texts[k];
            assert_eq!(t.style, styled.style);
            assert_eq!((t.enter, t.exit), (styled.enter, styled.exit));
            assert_eq!(
                (&t.text, t.start, t.y),
                (&before.text, before.start, before.y)
            );
        }
        i.undo();
        assert_eq!(i.project.texts[1].style, b.style, "one undo step");
        assert_eq!(i.project.texts[2].style, d.style);
        // The context menu copies the text it was opened on.
        i.text_selection = vec![ids[0], ids[1]];
        i.text_focus = Some(ids[1]);
        i.text_lane_context(0, 0.0, 0);
        i.copy_text_style();
        i.text_selection = vec![ids[2]];
        i.paste_text_style();
        assert_eq!(i.project.texts[2].style, styled.style);
    }

    #[test]
    fn the_playhead_snaps_to_clip_edges() {
        let env = crate::test_support::env();
        let c = env.editor();
        let mut i = c.inner.borrow_mut();
        photos(&mut i);
        i.snapping = true;
        let near = i.pps * 4.0 + 5.0;
        i.scrub(near, false);
        assert_eq!(i.playhead, s(4), "5 px from the edge");
        i.scrub(near, true);
        assert!(i.playhead > s(4), "Cmd/Ctrl: exactly there");
        let far = i.pps * 4.0 + 12.0;
        i.scrub(far, false);
        assert!(i.playhead > s(4), "too far to snap");
        i.snapping = false;
        i.scrub(near, false);
        assert!(i.playhead > s(4), "snapping off");
    }
}
