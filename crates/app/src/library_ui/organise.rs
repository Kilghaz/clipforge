//! Organising the library: folders, tags and metadata fixes (ADR-0013),
//! removal and "Show in folder". Part of `library_ui`; works
//! on the same `Inner` state.

use clipforge_core::MediaId;
use clipforge_library::TagId;
use slint::{ComponentHandle, SharedString};
use tracing::warn;

use super::{Inner, folder_from_int, folder_int};
use crate::library_view;
use crate::ui::LibraryState;

impl Inner {
    pub(super) fn open_folder(&mut self, id: i32) {
        self.view.folder = folder_from_int(id);
        let before = self.selection.ids.clone();
        self.selection.clear();
        self.set_selection_from(&before);
        self.refresh();
    }

    pub(super) fn new_folder(&mut self) {
        let Some(w) = self.state() else { return };
        let name = w
            .global::<crate::ui::Strings>()
            .get_new_folder()
            .to_string();
        let created = self.library.catalogue().create_folder(
            self.view.folder,
            &name,
            clipforge_library::now_ms(),
        );
        match created {
            Ok(f) => {
                // Folders only show without a search or filter.
                self.view.search.clear();
                self.view.filter = library_view::KindFilter::All;
                self.view.tags.clear();
                self.view.unused_only = false;
                self.view.blurry_only = false;
                let s = w.global::<LibraryState>();
                s.set_search_text(SharedString::default());
                s.set_filter_index(0);
                s.set_renaming_folder(folder_int(f.id));
                self.refresh();
            }
            Err(e) => warn!(error = %e, "cannot create folder"),
        }
    }

    pub(super) fn rename_folder(&mut self, id: i32, name: &str) {
        if let (Some(f), false) = (folder_from_int(id), name.trim().is_empty()) {
            let _ = self.library.catalogue().rename_folder(f, name);
        }
        if let Some(w) = self.state() {
            w.global::<LibraryState>().set_renaming_folder(-1);
        }
        self.refresh();
    }

    /// Moves the selection into a folder (-1: the top level).
    pub(super) fn move_selection_to(&mut self, id: i32) {
        let ids = self.selection.ordered(&self.ids);
        if ids.is_empty() {
            return;
        }
        if let Err(e) = self
            .library
            .catalogue()
            .set_folder(&ids, folder_from_int(id))
        {
            warn!(error = %e, "cannot move to folder");
        }
        self.refresh();
    }

    pub(super) fn create_tag(&mut self, label: &str, color: i32) {
        let label = label.trim();
        if label.is_empty() {
            return;
        }
        let assign = self
            .state()
            .is_some_and(|w| w.global::<LibraryState>().get_tag_assign_mode());
        let created = self.library.catalogue().create_tag(
            label,
            u8::try_from(color).unwrap_or(0),
            clipforge_library::now_ms(),
        );
        match created {
            Ok(tag) if assign => {
                let ids = self.selection.ordered(&self.ids);
                let _ = self.library.catalogue().set_tag(&ids, tag.id, true);
            }
            Ok(_) => {}
            Err(e) => warn!(error = %e, "cannot create tag"),
        }
        self.refresh();
    }

    /// Adds the tag to every selected item, or removes it when all have it.
    pub(super) fn toggle_tag_on_selection(&mut self, tag: TagId) {
        let ids = self.selection.ordered(&self.ids);
        self.toggle_tag_for(&ids, tag);
    }

    pub(super) fn toggle_tag_for(&mut self, ids: &[MediaId], tag: TagId) {
        if ids.is_empty() {
            return;
        }
        let all = {
            let cat = self.library.catalogue();
            ids.iter()
                .all(|id| cat.get(*id).is_ok_and(|r| r.organise.tags.contains(&tag)))
        };
        let _ = self.library.catalogue().set_tag(ids, tag, !all);
        self.refresh();
    }

    /// Right-click: the item joins the selection first (alone, unless it
    /// is already part of it).
    pub(super) fn cell_context(&mut self, index: usize) {
        let Some(id) = self.ids.get(index).copied() else {
            return;
        };
        if !self.selection.ids.contains(&id) {
            let before = self.selection.ids.clone();
            self.selection.click(&self.ids, index, false, false);
            self.set_selection_from(&before);
        }
        self.sync_tags();
        self.sync_menu_flags();
    }

    pub(super) fn rotate_selection(&mut self, turns: i32) {
        let ids = self.selection.ordered(&self.ids);
        self.rotate_ids(&ids, turns);
    }

    pub(super) fn rotate_ids(&mut self, ids: &[MediaId], turns: i32) {
        if ids.is_empty() {
            return;
        }
        if let Err(e) = self.library.rotate(ids, turns) {
            warn!(error = %e, "cannot rotate");
        }
        for id in ids {
            self.images.remove(id);
        }
        self.fixed(ids);
        self.refresh();
    }

    pub(super) fn set_captured(&mut self, ms: Option<i64>) {
        let ids = self.selection.ordered(&self.ids);
        if ids.is_empty() {
            return;
        }
        if let Err(e) = self.library.catalogue().set_captured_override(&ids, ms) {
            warn!(error = %e, "cannot set the capture date");
        }
        self.fixed(&ids);
        self.refresh();
    }

    /// Tells the editor about items whose date or rotation changed.
    pub(super) fn fixed(&self, ids: &[MediaId]) {
        let Some(hook) = self.media_fixed.clone() else {
            return;
        };
        let refs: Vec<clipforge_core::MediaRef> = {
            let cat = self.library.catalogue();
            ids.iter()
                .filter_map(|id| cat.get(*id).ok())
                .filter_map(|r| crate::editor_view::media_ref_for(&r))
                .collect()
        };
        if !refs.is_empty() {
            hook(refs);
        }
    }

    pub(super) fn remove_selected(&mut self) {
        let ids = self.selection.ordered(&self.ids);
        if ids.is_empty() {
            return;
        }
        if let Err(e) = self.library.remove(&ids) {
            warn!(error = %e, "remove failed");
        }
        self.selection.clear();
        self.refresh();
    }

    pub(super) fn reveal_selected(&self) {
        if let Some(id) = self.selection.ids.iter().next().copied() {
            self.reveal_id(id);
        }
    }

    pub(super) fn reveal_id(&self, id: MediaId) {
        if let Some(record) = self.library.catalogue().get(id).ok()
            && let Err(e) = clipforge_platform::reveal_in_file_manager(&record.path)
        {
            warn!(error = %e, "reveal failed");
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use i_slint_backend_testing::ElementHandle;
    use slint::ComponentHandle;
    use slint::platform::{PointerEventButton, WindowEvent};

    /// A real double-click (two quick press/release pairs) on a folder tile
    /// opens it: the first press must not be swallowed by the tile's focus.
    #[test]
    fn a_double_click_on_a_folder_opens_it() {
        let env = crate::test_support::env();
        env.window
            .window()
            .set_size(slint::LogicalSize::new(1400.0, 860.0));
        env.window.show().unwrap();
        let folder = env
            .library
            .catalogue()
            .create_folder(None, "Trip", clipforge_library::now_ms())
            .unwrap()
            .id;
        let c = env.library_controller();
        c.inner.borrow_mut().refresh();
        let tile = ElementHandle::find_by_accessible_label(&env.window, "Folder Trip")
            .next()
            .expect("folder tile");
        let (pos, size) = (tile.absolute_position(), tile.size());
        let at = slint::LogicalPosition::new(pos.x + size.width / 2.0, pos.y + size.height / 2.0);
        let win = env.window.window();
        win.dispatch_event(WindowEvent::PointerMoved { position: at });
        for _ in 0..2 {
            win.dispatch_event(WindowEvent::PointerPressed {
                position: at,
                button: PointerEventButton::Left,
            });
            win.dispatch_event(WindowEvent::PointerReleased {
                position: at,
                button: PointerEventButton::Left,
            });
        }
        assert_eq!(c.inner.borrow().view.folder, Some(folder), "opened");
    }
}
