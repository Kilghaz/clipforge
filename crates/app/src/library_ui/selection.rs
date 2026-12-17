//! Selection in the library grid: clicks, keyboard, marquee, drag and
//! drop (onto the timeline, the collage canvas or a folder), downloads.
//! Part of `library_ui`; works on the same `Inner` state.

use clipforge_core::MediaId;
use slint::ComponentHandle;

use super::{Inner, Marquee, Press, to_i32};
use crate::library_view::{self, GridNav, KeyMode, grid_nav, row_of};
use crate::ui::{LibraryState, Shell};

impl Inner {
    pub(super) fn set_selection_from(&mut self, before: &std::collections::HashSet<MediaId>) {
        let changed: Vec<MediaId> = before
            .symmetric_difference(&self.selection.ids)
            .copied()
            .collect();
        for id in changed {
            if let Some(&index) = self.index_of.get(&id) {
                let on = self.selection.ids.contains(&id);
                self.update_cell(index, |c| c.selected = on);
            }
        }
        self.sync_focus();
        self.sync_selection_count();
        self.refresh_inspector();
    }

    /// Moves the `focused` flag in the model to the selection's focus.
    pub(super) fn sync_focus(&mut self) {
        let focus = self.selection.focus;
        if focus == self.shown_focus {
            return;
        }
        if let Some(old) = self.shown_focus {
            self.update_cell(old, |c| c.focused = false);
        }
        if let Some(new) = focus {
            self.update_cell(new, |c| c.focused = true);
        }
        self.shown_focus = focus;
    }

    /// Tells the grid which row to scroll into view.
    pub(super) fn reveal_focus(&self) {
        let (Some(w), Some(f)) = (self.state(), self.selection.focus) else {
            return;
        };
        let s = w.global::<LibraryState>();
        s.set_focused_row(to_i32(self.folder_rows + row_of(f, self.columns)));
        s.set_focus_token(s.get_focus_token().wrapping_add(1));
    }

    pub(super) fn grid_navigate(&mut self, nav: i32, mode: i32, page_rows: i32) {
        let nav = match nav {
            0 => GridNav::Left,
            1 => GridNav::Right,
            2 => GridNav::Up,
            3 => GridNav::Down,
            4 => GridNav::Home,
            5 => GridNav::End,
            6 => GridNav::PageUp,
            _ => GridNav::PageDown,
        };
        let mode = match mode {
            1 => KeyMode::Extend,
            2 => KeyMode::FocusOnly,
            _ => KeyMode::Replace,
        };
        // The first key press after entering only lands on the entry item.
        let target = match self.selection.focus {
            Some(from) => grid_nav(
                from,
                self.ids.len(),
                self.columns,
                usize::try_from(page_rows).unwrap_or(1),
                nav,
            ),
            None => self.selection.entry_focus(&self.ids),
        };
        let Some(target) = target else { return };
        let before = self.selection.ids.clone();
        self.selection.key_select(&self.ids, target, mode);
        self.set_selection_from(&before);
        self.reveal_focus();
    }

    pub(super) fn grid_toggle_focused(&mut self) {
        if self.selection.focus.is_none() {
            self.selection.focus = self.selection.entry_focus(&self.ids);
        }
        let before = self.selection.ids.clone();
        self.selection.toggle_focused(&self.ids);
        self.set_selection_from(&before);
        self.reveal_focus();
    }

    /// Enter: the selection goes to the timeline; with nothing selected,
    /// the focused item does.
    pub(super) fn grid_activate(&self) {
        let mut ids = self.selection.ordered(&self.ids);
        if ids.is_empty()
            && let Some(id) = self.selection.focus.and_then(|f| self.ids.get(f))
        {
            ids.push(*id);
        }
        if let (false, Some(hook)) = (ids.is_empty(), self.add_to_timeline.clone()) {
            hook(ids);
        }
    }

    pub(super) fn grid_focus_entered(&mut self) {
        if self.selection.focus.is_none() {
            self.selection.focus = self.selection.entry_focus(&self.ids);
        }
        self.sync_focus();
        self.reveal_focus();
    }

    pub(super) fn sync_selection_count(&mut self) {
        // A new selection replaces an old result message.
        if self.result_since.is_some() {
            self.clear_result();
        }
        if let Some(w) = self.state() {
            let s = w.global::<LibraryState>();
            s.set_selected_count(to_i32(self.selection.ids.len()));
            s.set_selected_cloud_count(to_i32(self.selected_placeholders().len()));
        }
        // The Library menu follows the selection (not only the right-click).
        self.sync_menu_flags();
    }

    /// Selected items whose bytes are still in the cloud.
    pub(super) fn selected_placeholders(&self) -> Vec<MediaId> {
        let cat = self.library.catalogue();
        self.selection
            .ids
            .iter()
            .filter(|id| {
                cat.get(**id)
                    .is_ok_and(|r| r.cloud_state == clipforge_library::CloudState::Placeholder)
            })
            .copied()
            .collect()
    }

    pub(super) fn download_selected(&mut self) {
        if self.download.is_some() {
            return;
        }
        let ids = self.selected_placeholders();
        if ids.is_empty() {
            return;
        }
        let handle = self.library.download(ids);
        self.download = Some(handle.token);
    }

    pub(super) fn cancel_download(&self) {
        if let Some(token) = &self.download {
            token.cancel();
        }
    }

    pub(super) fn cell_pressed(&mut self, index: usize, shift: bool, toggle: bool) {
        let before = self.selection.ids.clone();
        let already = self
            .ids
            .get(index)
            .is_some_and(|id| self.selection.ids.contains(id));
        let mut select_on_release = false;
        if shift || toggle {
            self.selection.click(&self.ids, index, shift, toggle);
        } else if already {
            // Keep the group so it can be dragged; plain-select on release if no drag happens.
            select_on_release = true;
        } else {
            self.selection.click(&self.ids, index, false, false);
        }
        self.selection.focus = Some(index);
        self.set_selection_from(&before);
        self.press = Some(Press {
            index,
            start: None,
            dragging: false,
            select_on_release,
        });
    }

    pub(super) fn cell_drag_moved(&mut self, index: usize, x: f32, y: f32) {
        let Some(press) = self.press.as_mut() else {
            return;
        };
        if press.index != index {
            return;
        }
        let start = *press.start.get_or_insert((x, y));
        if !press.dragging {
            if (x - start.0).abs().max((y - start.1).abs()) < library_view::DRAG_THRESHOLD {
                return;
            }
            press.dragging = true;
            press.select_on_release = false;
        }
        let count = self.selection.ordered(&self.ids).len();
        let over = self.strip_point_for(x, y);
        let over_collage = self.collage_point_for(x, y).is_some();
        if let Some(w) = self.state() {
            let sh = w.global::<Shell>();
            sh.set_drag_active(true);
            sh.set_drag_x(x);
            sh.set_drag_y(y);
            sh.set_drag_count(to_i32(count));
            sh.set_drag_over_timeline(over.is_some() || over_collage);
        }
        if let Some(hook) = self.drop_hover.clone() {
            hook(over);
        }
        if let Some(hook) = self.collage_hover.clone() {
            hook(over_collage);
        }
    }

    pub(super) fn cell_released(&mut self, index: usize, x: f32, y: f32) {
        let Some(press) = self.press.take() else {
            return;
        };
        if press.index != index {
            return;
        }
        if press.dragging {
            if let Some(w) = self.state() {
                let sh = w.global::<Shell>();
                sh.set_drag_active(false);
                sh.set_drag_over_timeline(false);
            }
            if let Some(hook) = self.drop_hover.clone() {
                hook(None);
            }
            if let Some(hook) = self.collage_hover.clone() {
                hook(false);
            }
            // Dropped on the collage in the inspector: into its cells.
            if let (Some(at), Some(add)) =
                (self.collage_point_for(x, y), self.add_to_collage.clone())
            {
                let ids = self.selection.ordered(&self.ids);
                if !ids.is_empty() {
                    add(ids, Some(at));
                }
                return;
            }
            // Dropped on a folder tile or a breadcrumb: move there.
            let target = self.state().map_or(-2, |w| {
                let s = w.global::<LibraryState>();
                let t = s.get_drop_folder();
                s.set_drop_folder(-2);
                t
            });
            if target >= -1 {
                self.move_selection_to(target);
                return;
            }
            if let (Some((strip_x, strip_y)), Some(insert)) =
                (self.strip_point_for(x, y), self.drop_insert.clone())
            {
                let ids = self.selection.ordered(&self.ids);
                if !ids.is_empty() {
                    insert(ids, strip_x, strip_y);
                }
            }
        } else if press.select_on_release {
            let before = self.selection.ids.clone();
            self.selection.click(&self.ids, index, false, false);
            self.set_selection_from(&before);
        }
    }

    /// If the window point is over the inspector's collage canvas (a
    /// collage is selected), the point as fractions of the canvas.
    pub(super) fn collage_point_for(&self, x: f32, y: f32) -> Option<(f32, f32)> {
        let w = self.state()?;
        let s = w.global::<crate::ui::EditorState>();
        if !s.get_has_collage_target() {
            return None;
        }
        let r = s.get_collage_drop_rect();
        (r.width > 0.0
            && r.height > 0.0
            && x >= r.x
            && x <= r.x + r.width
            && y >= r.y
            && y <= r.y + r.height)
            .then(|| ((x - r.x) / r.width, (y - r.y) / r.height))
    }

    /// If the window point is over the timeline strip, its x in strip
    /// content pixels and its y from the strip's top.
    pub(super) fn strip_point_for(&self, x: f32, y: f32) -> Option<(f32, f32)> {
        let w = self.state()?;
        let r = w.get_editor_strip_rect();
        (x >= r.x && x <= r.x + r.width && y >= r.y && y <= r.y + r.height)
            .then_some((x - r.x + r.scroll, y - r.y))
    }

    pub(super) fn marquee_start(&mut self, x: f32, y: f32, additive: bool) {
        let before = self.selection.ids.clone();
        if !additive {
            self.selection.clear();
            self.set_selection_from(&before);
        }
        self.marquee = Some(Marquee {
            start: (x, y),
            base: self.selection.ids.clone(),
            additive,
        });
        if let Some(w) = self.state() {
            w.global::<LibraryState>().set_marquee_visible(false);
        }
    }

    pub(super) fn marquee_move(&mut self, x: f32, y: f32) {
        let Some(m) = self.marquee.clone() else {
            return;
        };
        let (sx, sy) = m.start;
        // Grid coordinates below the folder rows.
        let row_h = if self.list_mode {
            library_view::LIST_ROW_HEIGHT
        } else {
            library_view::ROW_HEIGHT
        };
        #[allow(clippy::cast_precision_loss)]
        let off = self.folder_rows as f32 * row_h;
        let (a, b) = ((m.start.0, m.start.1 - off), (x, y - off));
        let hits = if self.list_mode {
            library_view::rows_in_band(self.ids.len(), a.1, b.1)
        } else {
            library_view::cells_in_rect(self.ids.len(), self.columns, a, b)
        };
        let before = self.selection.ids.clone();
        self.selection
            .marquee(&self.ids, &hits, &m.base, m.additive);
        self.set_selection_from(&before);
        if let Some(w) = self.state() {
            let s = w.global::<LibraryState>();
            s.set_marquee_visible(true);
            s.set_marquee_x(sx.min(x));
            s.set_marquee_y(sy.min(y));
            s.set_marquee_w((x - sx).abs());
            s.set_marquee_h((y - sy).abs());
        }
    }

    pub(super) fn marquee_end(&mut self) {
        self.marquee = None;
        if let Some(w) = self.state() {
            w.global::<LibraryState>().set_marquee_visible(false);
        }
    }

    /// Ctrl/Cmd+A in the library: select every visible item.
    pub(super) fn select_all(&mut self) {
        let before = self.selection.ids.clone();
        self.selection.ids.extend(self.ids.iter().copied());
        self.set_selection_from(&before);
    }

    /// Escape in the library: drop the selection.
    pub(super) fn clear_selection(&mut self) {
        let before = self.selection.ids.clone();
        self.selection.clear();
        self.set_selection_from(&before);
    }

    /// Escape during a drag: abandon it without dropping anything.
    pub(super) fn cancel_drag(&mut self) {
        let Some(press) = self.press.take() else {
            return;
        };
        if press.dragging {
            if let Some(w) = self.state() {
                let sh = w.global::<Shell>();
                sh.set_drag_active(false);
                sh.set_drag_over_timeline(false);
            }
            if let Some(hook) = self.drop_hover.clone() {
                hook(None);
            }
            if let Some(hook) = self.collage_hover.clone() {
                hook(false);
            }
        }
        self.marquee_end();
    }
}
