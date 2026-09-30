//! Timeline gestures: trim, transition drag, clip press / drag / release
//! and the clips as shown while one is in progress. Part of `editor_ui`;
//! works on the same `Inner` state.

use std::sync::Arc;

use clipforge_core::{Command, Ticks};
use slint::ComponentHandle;

use super::Inner;
use crate::editor_view::{self, layout};
use crate::ui::EditorState;

/// An edge drag (trim) in progress: the edge's x when it started and the
/// clips as they would be now (shown live, applied on release).
#[derive(Clone, Debug)]
pub(super) struct TrimState {
    index: usize,
    left: bool,
    edge_x: f32,
    shown: Vec<clipforge_core::Clip>,
    /// Escape was pressed; ignore further moves until the button is released.
    cancelled: bool,
}

/// A drag of a clip's transition line: the pointer x when it started and
/// the clips as they would be now (shown live, applied on release).
#[derive(Clone, Debug)]
pub(super) struct TransitionDrag {
    index: usize,
    from_x: f32,
    shown: Vec<clipforge_core::Clip>,
    cancelled: bool,
}

impl Inner {
    /// Clips as currently displayed: the project, with a trim or an
    /// in-place move in progress applied. Display only; the project changes
    /// on release.
    pub(super) fn display_clips(&self) -> std::borrow::Cow<'_, [clipforge_core::Clip]> {
        if let Some(t) = self.trim.as_ref().filter(|t| !t.cancelled) {
            return std::borrow::Cow::Borrowed(&t.shown);
        }
        if let Some(d) = self.transition_drag.as_ref().filter(|d| !d.cancelled) {
            return std::borrow::Cow::Borrowed(&d.shown);
        }
        match &self.shifted {
            Some(shown) => std::borrow::Cow::Borrowed(shown),
            None => std::borrow::Cow::Borrowed(&self.project.clips),
        }
    }

    pub(super) fn display_boxes(&self) -> Vec<editor_view::ClipBox> {
        layout(&self.display_clips(), self.pps)
    }

    /// Width of each clip's transition overlay in px: the overlap with its
    /// neighbour, or the fade in from black when it does not overlap.
    pub(super) fn display_overlays(
        &self,
        clips: &[clipforge_core::Clip],
        boxes: &[editor_view::ClipBox],
    ) -> Vec<f32> {
        let px = |t: Ticks| {
            #[allow(clippy::cast_possible_truncation)]
            let secs = t.as_seconds_f64() as f32;
            secs * self.pps
        };
        boxes
            .iter()
            .enumerate()
            .map(|(i, b)| {
                let entry = clipforge_core::timeline::entry_overlap(clips, i);
                if entry > Ticks::ZERO {
                    px(entry).min(b.width / 2.0)
                } else {
                    b.overlap
                }
            })
            .collect()
    }

    /// Source length of every clip that is a video (trim limits).
    pub(super) fn naturals(&self) -> Vec<Option<Ticks>> {
        self.project
            .clips
            .iter()
            .map(|c| {
                if c.is_collage() {
                    // A collage stops at its shortest video.
                    return self.project.collage_limit(c);
                }
                c.is_video()
                    .then(|| self.project.media.get(&c.media).and_then(|m| m.duration))
                    .flatten()
            })
            .collect()
    }

    /// Starts a trim gesture on first move: remembers where the edge was.
    pub(super) fn begin_trim(&self, index: usize, left: bool) -> Option<TrimState> {
        self.project.clips.get(index)?;
        let boxes = layout(&self.project.clips, self.pps);
        let b = boxes.get(index)?;
        Some(TrimState {
            index,
            left,
            edge_x: if left { b.x } else { b.x + b.width },
            shown: self.project.clips.clone(),
            cancelled: false,
        })
    }

    pub(super) fn trimmed(&self, state: &TrimState, x: f32) -> Vec<clipforge_core::Clip> {
        let dt = Ticks::from_seconds_f64(f64::from((x - state.edge_x) / self.pps));
        editor_view::trim_in_place(
            &self.project.clips,
            state.index,
            state.left,
            dt,
            &self.naturals(),
        )
    }

    pub(super) fn trim_dragged(&mut self, idx: i32, left: bool, x: f32) {
        let Ok(index) = usize::try_from(idx) else {
            return;
        };
        let mut state = match self.trim.take() {
            Some(t) if t.cancelled => {
                self.trim = Some(t);
                return;
            }
            Some(t) if t.index == index && t.left == left => t,
            _ => match self.begin_trim(index, left) {
                Some(t) => t,
                None => return,
            },
        };
        state.shown = self.trimmed(&state, x);
        self.trim = Some(state);
        // Preview the new first / last frame from the displayed clips.
        let mut shown = self.project.clone();
        shown.clips = self.display_clips().into_owned();
        let places = clipforge_core::timeline::placements(&shown.clips);
        if let Some(p) = places.get(index) {
            self.playhead = if left {
                p.start
            } else {
                p.end - Ticks::from_flicks(1)
            };
        }
        self.snapshot = Arc::new(shown);
        self.set_playing(false);
        self.preview_dirty = true;
        self.sync_timeline();
    }

    pub(super) fn trim_released(&mut self, idx: i32, left: bool, x: f32) {
        let Some(state) = self.trim.take() else {
            return;
        };
        let Ok(index) = usize::try_from(idx) else {
            return;
        };
        if state.cancelled || state.index != index || state.left != left {
            self.sync_all();
            return;
        }
        let shown = self.trimmed(&state, x);
        self.apply_edited(shown);
    }

    /// Applies edited copies of the clips (a trim or an in-place move) as
    /// one undo step, or just redraws when nothing changed.
    pub(super) fn apply_edited(&mut self, shown: Vec<clipforge_core::Clip>) {
        let entries: Vec<(usize, clipforge_core::Clip)> = shown
            .into_iter()
            .enumerate()
            .filter(|(i, c)| self.project.clips.get(*i) != Some(c))
            .collect();
        if entries.is_empty() {
            self.sync_all();
            return;
        }
        self.apply(Command::UpdateClips { entries });
        self.preview_dirty = true;
    }

    /// Escape during a trim: back to the original trim, no undo step.
    pub(super) fn cancel_trim(&mut self) -> bool {
        match self.trim.as_mut() {
            Some(t) if !t.cancelled => {
                t.cancelled = true;
                self.sync_all();
                self.preview_dirty = true;
                true
            }
            _ => false,
        }
    }

    pub(super) fn transition_shown(&self, d: &TransitionDrag, x: f32) -> Vec<clipforge_core::Clip> {
        let dt = Ticks::from_seconds_f64(f64::from((x - d.from_x) / self.pps));
        editor_view::drag_transition(&self.project.clips, d.index, dt, &self.naturals())
    }

    pub(super) fn transition_dragged(&mut self, idx: i32, x: f32) {
        let Ok(index) = usize::try_from(idx) else {
            return;
        };
        let mut d = match self.transition_drag.take() {
            Some(d) if d.cancelled => {
                self.transition_drag = Some(d);
                return;
            }
            Some(d) if d.index == index => d,
            _ => {
                if index >= self.project.clips.len() {
                    return;
                }
                TransitionDrag {
                    index,
                    from_x: x,
                    shown: self.project.clips.clone(),
                    cancelled: false,
                }
            }
        };
        d.shown = self.transition_shown(&d, x);
        self.transition_drag = Some(d);
        self.sync_timeline();
    }

    pub(super) fn transition_released(&mut self, idx: i32, x: f32) {
        let Some(d) = self.transition_drag.take() else {
            return;
        };
        if d.cancelled || usize::try_from(idx) != Ok(d.index) {
            self.sync_timeline();
            return;
        }
        let shown = self.transition_shown(&d, x);
        self.apply_edited(shown);
    }

    /// Escape during a transition drag: back to the old time.
    pub(super) fn cancel_transition_drag(&mut self) -> bool {
        match self.transition_drag.as_mut() {
            Some(d) if !d.cancelled => {
                d.cancelled = true;
                self.sync_timeline();
                true
            }
            _ => false,
        }
    }

    /// Escape during a clip drag: the clip stays where it was.
    pub(super) fn cancel_shift(&mut self) -> bool {
        if self.drag.take().is_none() {
            return false;
        }
        self.shifted = None;
        self.drag_from = None;
        self.drag_live = false;
        if let Some(w) = self.state() {
            w.global::<EditorState>().set_drop_marker(-1);
        }
        self.sync_timeline();
        true
    }

    pub(super) fn clip_pressed(&mut self, idx: i32, shift: bool, toggle: bool) {
        self.set_preview_focused(false);
        let Ok(index) = usize::try_from(idx) else {
            return;
        };
        self.leave_music();
        self.leave_texts();
        let already_selected = self
            .project
            .clips
            .get(index)
            .is_some_and(|c| self.selection.ids.contains(&c.id));
        if already_selected && !shift && !toggle {
            // Keep the group for dragging; the keyboard continues from here.
            self.selection.set_focus(&self.project.clips, index);
        } else {
            self.selection
                .click(&self.project.clips, index, shift, toggle);
        }
        self.drag = Some((index, already_selected && !shift && !toggle));
        self.drag_from = None;
        self.drag_live = false;
        self.shifted = None;
        // Move the playhead to the clip start for immediate feedback.
        if let Some(p) = clipforge_core::timeline::placements(&self.project.clips).get(index) {
            self.playhead = p.start;
            self.preview_dirty = true;
        }
        self.sync_timeline();
    }

    /// The clips being dragged: the selection if the pressed clip is in it.
    pub(super) fn dragged_indices(&self, pressed: usize) -> Vec<usize> {
        if self
            .project
            .clips
            .get(pressed)
            .is_some_and(|c| self.selection.ids.contains(&c.id))
        {
            self.selection.indices(&self.project.clips)
        } else {
            vec![pressed]
        }
    }

    /// The dragged clips moved in place by the pointer's travel (the other
    /// clips stay); `None` before the first move or when nothing changes.
    pub(super) fn shift_for(&self, pressed: usize, x: f32) -> Option<Vec<clipforge_core::Clip>> {
        let from = self.drag_from?;
        let dt = editor_view::whole_frames(
            Ticks::from_seconds_f64(f64::from((x - from) / self.pps)),
            self.project.settings.frame_rate,
        );
        let moving = self.dragged_indices(pressed);
        let shown = editor_view::move_in_place(&self.project.clips, &moving, dt);
        (shown != self.project.clips).then_some(shown)
    }

    /// Insert index while a drag reorders: past the middle of another
    /// clip, or anywhere with Alt/Option. `None`: it moves in place.
    pub(super) fn reorder_to(&self, pressed: usize, x: f32, alt: bool) -> Option<usize> {
        let boxes = layout(&self.project.clips, self.pps);
        if alt {
            return Some(editor_view::drop_index(&boxes, x));
        }
        editor_view::reorder_target(&boxes, &self.dragged_indices(pressed), x)
    }

    pub(super) fn clip_dragged(&mut self, x: f32, alt: bool) {
        let Some((pressed, _)) = self.drag else {
            return;
        };
        let from = *self.drag_from.get_or_insert(x);
        // A click with a little jitter is a click, not a move.
        if !self.drag_live && (x - from).abs() < editor_view::DRAG_THRESHOLD {
            return;
        }
        self.drag_live = true;
        // In place (never pushing other clips) until the pointer passes the
        // middle of another clip; then the insert marker shows the reorder.
        let to = self.reorder_to(pressed, x, alt);
        self.shifted = if to.is_some() {
            None
        } else {
            self.shift_for(pressed, x)
        };
        let boxes = layout(&self.project.clips, self.pps);
        if let Some(w) = self.state() {
            let s = w.global::<EditorState>();
            match to {
                Some(to) => {
                    let marker_x = if to < boxes.len() {
                        boxes[to].x
                    } else {
                        editor_view::strip_width(&boxes)
                    };
                    s.set_drop_marker(i32::try_from(to).unwrap_or(-1));
                    s.set_drop_marker_x(marker_x);
                }
                None => s.set_drop_marker(-1),
            }
        }
        self.sync_timeline();
    }

    pub(super) fn clip_released(&mut self, x: f32, alt: bool) {
        let Some((pressed_index, was_selected)) = self.drag.take() else {
            return;
        };
        self.shifted = None;
        let dragged = self.drag_live;
        if let Some(w) = self.state() {
            w.global::<EditorState>().set_drop_marker(-1);
        }
        if !dragged {
            self.drag_from = None;
            // A plain click on an already selected clip makes it the only selection.
            if was_selected {
                self.selection
                    .click(&self.project.clips, pressed_index, false, false);
                self.sync_timeline();
            }
            return;
        }
        if let Some(to) = self.reorder_to(pressed_index, x, alt) {
            self.drag_from = None;
            self.drag_live = false;
            let moving = self.dragged_indices(pressed_index);
            match editor_view::reorder_command(self.project.clips.len(), &moving, to) {
                Some(cmd) => {
                    self.apply(cmd);
                    self.preview_dirty = true;
                }
                None => self.sync_timeline(),
            }
            return;
        }
        let shown = self.shift_for(pressed_index, x);
        self.drag_from = None;
        self.drag_live = false;
        match shown {
            Some(shown) => self.apply_edited(shown),
            None => self.sync_timeline(),
        }
    }
}
