//! Deleting a library folder with everything in it, after asking (#23).
//! Part of `library_ui`; works on the same `Inner` state.

use clipforge_library::FolderId;
use slint::ComponentHandle;
use tracing::warn;

use super::{Inner, folder_from_int, folder_int};
use crate::ui::LibraryState;

impl Inner {
    /// "Delete folder": an empty folder goes at once, otherwise the
    /// confirmation shows the name and how many items go with it.
    pub(super) fn request_delete_folder(&mut self, id: i32) {
        let Some(folder) = folder_from_int(id) else {
            return;
        };
        let (subtree, count) = {
            let cat = self.library.catalogue();
            (cat.folder_subtree(folder), cat.folder_item_count(folder))
        };
        let (subtree, count) = match (subtree, count) {
            (Ok(s), Ok(c)) => (s, c),
            (Err(e), _) | (_, Err(e)) => {
                warn!(error = %e, "cannot look at the folder to delete");
                return;
            }
        };
        if subtree.len() <= 1 && count == 0 {
            self.delete_folder_now(folder);
            self.focus_grid();
            return;
        }
        let name = self
            .folders
            .iter()
            .find(|f| f.id == folder)
            .map(|f| f.name.clone())
            .unwrap_or_default();
        self.pending_folder_delete = Some(folder);
        if let Some(w) = self.state() {
            let s = w.global::<LibraryState>();
            s.set_confirm_delete_name(name.into());
            s.set_confirm_delete_count(i32::try_from(count).unwrap_or(i32::MAX));
            s.set_confirm_delete_folder(folder_int(folder));
        }
    }

    /// "Delete" in the confirmation.
    pub(super) fn confirm_delete_folder(&mut self) {
        let pending = self.pending_folder_delete.take();
        self.reset_delete_confirmation();
        if let Some(folder) = pending {
            self.delete_folder_now(folder);
        }
        self.focus_grid();
    }

    /// "Cancel" or Esc in the confirmation.
    pub(super) fn dismiss_delete_folder(&mut self) {
        self.pending_folder_delete = None;
        self.reset_delete_confirmation();
        self.focus_grid();
    }

    /// The dialog (or the deleted tile) held the focus: give it back to the
    /// grid, so the arrow keys keep working.
    fn focus_grid(&self) {
        if let Some(w) = self.state() {
            let s = w.global::<LibraryState>();
            s.set_grid_focus_token(s.get_grid_focus_token().wrapping_add(1));
        }
    }

    fn reset_delete_confirmation(&self) {
        if let Some(w) = self.state() {
            let s = w.global::<LibraryState>();
            s.set_confirm_delete_folder(-1);
            s.set_confirm_delete_name(Default::default());
            s.set_confirm_delete_count(0);
        }
    }

    fn delete_folder_now(&mut self, folder: FolderId) {
        // The shown folder, or one below the deleted one: show its parent.
        let parent = self
            .folders
            .iter()
            .find(|f| f.id == folder)
            .and_then(|f| f.parent);
        let shown_inside = match (
            self.view.folder,
            self.library.catalogue().folder_subtree(folder),
        ) {
            (Some(open), Ok(subtree)) => subtree.contains(&open),
            _ => false,
        };
        match self.library.delete_folder(folder) {
            Ok(gone) => {
                let removed: std::collections::HashSet<_> = gone.media.iter().copied().collect();
                if shown_inside {
                    self.view.folder = parent;
                }
                let before = self.selection.ids.clone();
                self.selection.ids.retain(|id| !removed.contains(id));
                self.selection.anchor = None;
                self.selection.focus = None;
                self.refresh();
                // Keeps the shown selection in step with the dropped ids.
                self.set_selection_from(&before);
            }
            Err(e) => {
                warn!(error = %e, "cannot delete the folder");
                self.refresh();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use clipforge_core::MediaId;
    use clipforge_library::FolderId;
    use slint::ComponentHandle;

    use crate::test_support::{TestEnv, env};
    use crate::ui::LibraryState;

    fn folder(env: &TestEnv, parent: Option<FolderId>, name: &str) -> FolderId {
        env.library
            .catalogue()
            .create_folder(parent, name, 1)
            .unwrap()
            .id
    }

    /// Italy (2 photos) with a subfolder Rome (1 photo); a loose photo.
    fn italy(env: &TestEnv) -> (FolderId, FolderId, Vec<MediaId>, MediaId) {
        let italy = folder(env, None, "Italy");
        let rome = folder(env, Some(italy), "Rome");
        let mut gone = env.import(&["photo_landscape.jpg", "photo_portrait.png"], Some(italy));
        gone.extend(env.import(&["photo_square.tif"], Some(rome)));
        let kept = env.import(&["video_sdr_h264.mp4"], None)[0];
        (italy, rome, gone, kept)
    }

    fn props(env: &TestEnv) -> (i32, String, i32) {
        let s = env.window.global::<LibraryState>();
        (
            s.get_confirm_delete_folder(),
            s.get_confirm_delete_name().to_string(),
            s.get_confirm_delete_count(),
        )
    }

    fn exists(env: &TestEnv, f: FolderId) -> bool {
        env.library
            .catalogue()
            .folders()
            .unwrap()
            .iter()
            .any(|x| x.id == f)
    }

    #[test]
    fn deleting_a_non_empty_folder_asks_first() {
        let env = env();
        let (italy, rome, gone, _) = italy(&env);
        let c = env.library_controller();
        c.inner.borrow_mut().refresh();
        c.inner.borrow_mut().request_delete_folder(italy.0 as i32);
        assert_eq!(props(&env), (italy.0 as i32, "Italy".to_owned(), 3));
        assert!(exists(&env, italy) && exists(&env, rome));
        assert!(env.library.catalogue().get(gone[0]).is_ok());
    }

    fn token(env: &TestEnv) -> i32 {
        env.window.global::<LibraryState>().get_grid_focus_token()
    }

    #[test]
    fn the_grid_gets_the_focus_back_after_every_way_out() {
        let env = env();
        let (italy, _, _, _) = italy(&env);
        let empty = folder(&env, None, "Empty");
        let c = env.library_controller();
        c.inner.borrow_mut().refresh();
        let t0 = token(&env);
        // Cancel / Esc.
        c.inner.borrow_mut().request_delete_folder(italy.0 as i32);
        assert_eq!(token(&env), t0, "asking does not move the focus");
        c.inner.borrow_mut().dismiss_delete_folder();
        assert_eq!(token(&env), t0 + 1);
        // Delete / Return.
        c.inner.borrow_mut().request_delete_folder(italy.0 as i32);
        c.inner.borrow_mut().confirm_delete_folder();
        assert_eq!(token(&env), t0 + 2);
        // An empty folder goes without a dialog.
        c.inner.borrow_mut().request_delete_folder(empty.0 as i32);
        assert_eq!(token(&env), t0 + 3);
    }

    #[test]
    fn cancel_changes_nothing() {
        let env = env();
        let (italy, rome, gone, _) = italy(&env);
        let c = env.library_controller();
        c.inner.borrow_mut().refresh();
        c.inner.borrow_mut().request_delete_folder(italy.0 as i32);
        c.inner.borrow_mut().dismiss_delete_folder();
        assert_eq!(props(&env), (-1, String::new(), 0));
        assert!(exists(&env, italy) && exists(&env, rome));
        assert!(env.library.catalogue().get(gone[2]).is_ok());
        // A late "Delete" does nothing either.
        c.inner.borrow_mut().confirm_delete_folder();
        assert!(exists(&env, italy));
    }

    #[test]
    fn confirming_deletes_folder_subfolders_and_items() {
        let env = env();
        let (italy, rome, gone, kept) = italy(&env);
        let c = env.library_controller();
        c.inner.borrow_mut().refresh();
        c.inner.borrow_mut().request_delete_folder(italy.0 as i32);
        c.inner.borrow_mut().confirm_delete_folder();
        assert_eq!(props(&env).0, -1);
        assert!(!exists(&env, italy) && !exists(&env, rome));
        for id in gone {
            assert!(env.library.catalogue().get(id).is_err());
        }
        assert!(env.library.catalogue().get(kept).is_ok());
    }

    #[test]
    fn an_empty_folder_goes_without_asking() {
        let env = env();
        let empty = folder(&env, None, "Empty");
        let c = env.library_controller();
        c.inner.borrow_mut().refresh();
        c.inner.borrow_mut().request_delete_folder(empty.0 as i32);
        assert_eq!(props(&env).0, -1);
        assert!(!exists(&env, empty));
    }

    #[test]
    fn deleting_the_open_folder_shows_its_parent() {
        let env = env();
        let (italy, rome, _, _) = italy(&env);
        let top = folder(&env, None, "Top");
        let c = env.library_controller();
        c.inner.borrow_mut().refresh();
        // The open folder itself.
        c.inner.borrow_mut().view.folder = Some(rome);
        c.inner.borrow_mut().request_delete_folder(rome.0 as i32);
        c.inner.borrow_mut().confirm_delete_folder();
        assert_eq!(c.inner.borrow().view.folder, Some(italy));
        // An ancestor of the open folder.
        let deep = folder(&env, Some(top), "Deep");
        let deeper = folder(&env, Some(deep), "Deeper");
        env.import(&["photo_square.tif"], Some(deeper));
        c.inner.borrow_mut().refresh();
        c.inner.borrow_mut().view.folder = Some(deeper);
        c.inner.borrow_mut().request_delete_folder(deep.0 as i32);
        c.inner.borrow_mut().confirm_delete_folder();
        assert_eq!(c.inner.borrow().view.folder, Some(top));
        // A folder elsewhere leaves the shown one alone.
        let other = folder(&env, None, "Other");
        c.inner.borrow_mut().refresh();
        c.inner.borrow_mut().view.folder = Some(top);
        c.inner.borrow_mut().request_delete_folder(other.0 as i32);
        assert_eq!(c.inner.borrow().view.folder, Some(top));
    }

    #[test]
    fn removed_items_leave_the_selection() {
        let env = env();
        let (italy, _, gone, kept) = italy(&env);
        let c = env.library_controller();
        c.inner.borrow_mut().refresh();
        {
            let mut i = c.inner.borrow_mut();
            i.selection.ids.insert(gone[0]);
            i.selection.ids.insert(kept);
        }
        c.inner.borrow_mut().request_delete_folder(italy.0 as i32);
        c.inner.borrow_mut().confirm_delete_folder();
        let i = c.inner.borrow();
        assert_eq!(i.selection.ids.iter().copied().collect::<Vec<_>>(), [kept]);
    }
}
