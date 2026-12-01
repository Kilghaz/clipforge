//! The file dialogs behind "Import files…" and "Import folder…" (#22), behind
//! a seam so tests can stand in for the native dialog.

use std::path::PathBuf;
use std::rc::Rc;

use clipforge_media::MediaKind;
use i_slint_backend_winit::WinitWindowAccessor;
use slint::ComponentHandle;
use tracing::{debug, warn};

use crate::ui::MainWindow;

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum PickKind {
    Files,
    Folders,
}

/// Shows the system dialog; returns the picked paths (empty on cancel).
pub(crate) type Picker = Rc<dyn Fn(PickKind) -> Vec<PathBuf>>;

/// The real picker: rfd, parented to the main window so the dialog is modal
/// to it and opens in front of it.
pub(crate) fn system_picker(window: slint::Weak<MainWindow>) -> Picker {
    Rc::new(move |kind| {
        let mut dialog = rfd::FileDialog::new();
        if kind == PickKind::Files {
            let exts: Vec<&str> = MediaKind::supported_extensions().collect();
            dialog = dialog.add_filter("Media", &exts);
        }
        let parented = window.upgrade().and_then(|main| {
            // rfd copies the raw handles at once; the modal loop runs
            // outside the closure.
            main.window()
                .with_winit_window(|w| dialog.clone().set_parent(w))
        });
        let dialog = match parented {
            Some(d) => d,
            None => {
                warn!("no winit window to parent the file dialog to");
                dialog
            }
        };
        let picked = match kind {
            PickKind::Files => dialog.pick_files(),
            PickKind::Folders => dialog.pick_folders(),
        }
        .unwrap_or_default();
        debug!(?kind, count = picked.len(), "file dialog closed");
        picked
    })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
    use std::cell::RefCell;

    use clipforge_library::Query;

    use super::*;
    use crate::test_support::{env, fixture};
    use crate::ui::LibraryState;

    fn fake(paths: Vec<PathBuf>) -> (Picker, Rc<RefCell<Vec<PickKind>>>) {
        let seen = Rc::new(RefCell::new(Vec::new()));
        let s = Rc::clone(&seen);
        (
            Rc::new(move |kind| {
                s.borrow_mut().push(kind);
                paths.clone()
            }),
            seen,
        )
    }

    fn count(e: &crate::test_support::TestEnv) -> u64 {
        e.library.catalogue().count(&Query::default()).unwrap()
    }

    fn open_folder(
        e: &crate::test_support::TestEnv,
    ) -> (
        crate::library_ui::LibraryController,
        clipforge_library::FolderId,
    ) {
        let folder = e
            .library
            .catalogue()
            .create_folder(None, "Trip", clipforge_library::now_ms())
            .unwrap()
            .id;
        let c = e.library_controller();
        c.inner.borrow_mut().view.folder = Some(folder);
        (c, folder)
    }

    fn copy_fixture(e: &crate::test_support::TestEnv, dir: &str, name: &str) -> PathBuf {
        let d = e.dirs.data.join(dir);
        std::fs::create_dir_all(&d).unwrap();
        let to = d.join(name);
        std::fs::copy(fixture(name), &to).unwrap();
        to
    }

    #[test]
    fn import_files_button_imports_into_the_open_folder() {
        let e = env();
        let (c, folder) = open_folder(&e);
        let photo = copy_fixture(&e, "pick", "photo_landscape.jpg");
        let (picker, seen) = fake(vec![photo.clone()]);
        c.set_picker(picker);
        e.window.global::<LibraryState>().invoke_add_files();
        e.run_jobs();
        let rec = e.library.catalogue().find_by_path(&photo).unwrap().unwrap();
        assert_eq!(rec.organise.folder, Some(folder));
        assert_eq!(*seen.borrow(), vec![PickKind::Files]);
    }

    #[test]
    fn import_folder_button_imports_into_the_open_folder() {
        let e = env();
        let (c, folder) = open_folder(&e);
        let a = copy_fixture(&e, "dir", "photo_landscape.jpg");
        let b = copy_fixture(&e, "dir", "photo_portrait.png");
        let (picker, seen) = fake(vec![a.parent().unwrap().to_path_buf()]);
        c.set_picker(picker);
        e.window.global::<LibraryState>().invoke_add_folder();
        e.run_jobs();
        for p in [a, b] {
            let rec = e.library.catalogue().find_by_path(&p).unwrap().unwrap();
            assert_eq!(rec.organise.folder, Some(folder));
        }
        assert_eq!(*seen.borrow(), vec![PickKind::Folders]);
    }

    #[test]
    fn cancelling_the_dialog_imports_nothing() {
        let e = env();
        let (c, _) = open_folder(&e);
        let (picker, seen) = fake(Vec::new());
        c.set_picker(picker);
        let state = e.window.global::<LibraryState>();
        state.invoke_add_files();
        state.invoke_add_folder();
        e.run_jobs();
        assert_eq!(count(&e), 0);
        assert_eq!(seen.borrow().len(), 2);
    }

    #[test]
    fn the_menu_and_the_empty_state_use_the_same_callbacks() {
        // Header, empty state and app menu all call LibraryState's two
        // callbacks (checked in tests/ui/library_dialogs.rs); both go
        // through the injected picker.
        let e = env();
        let c = e.library_controller();
        let (picker, seen) = fake(Vec::new());
        c.set_picker(picker);
        let state = e.window.global::<LibraryState>();
        state.invoke_add_folder();
        state.invoke_add_files();
        assert_eq!(*seen.borrow(), vec![PickKind::Folders, PickKind::Files]);
    }
}
