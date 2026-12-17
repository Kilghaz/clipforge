//! Will hold library dialog tests, #22 and #23.

// #22 import buttons (ST-06)
mod import_buttons {
    use std::cell::Cell;
    use std::rc::Rc;

    use i_slint_backend_testing::ElementHandle;
    use slint::ComponentHandle;
    use slint::platform::{PointerEventButton, WindowEvent};

    use crate::support::*;
    use crate::ui::LibraryState;

    fn click(w: &crate::ui::MainWindow, label: &str) {
        let e = only(ElementHandle::find_by_accessible_label(w, label), label);
        let at = centre(&e);
        w.window()
            .dispatch_event(WindowEvent::PointerMoved { position: at });
        w.window().dispatch_event(WindowEvent::PointerPressed {
            position: at,
            button: PointerEventButton::Left,
        });
        w.window().dispatch_event(WindowEvent::PointerReleased {
            position: at,
            button: PointerEventButton::Left,
        });
    }

    fn counters(w: &crate::ui::MainWindow) -> (Rc<Cell<u32>>, Rc<Cell<u32>>) {
        let files = Rc::new(Cell::new(0));
        let folders = Rc::new(Cell::new(0));
        let s = w.global::<LibraryState>();
        let f = Rc::clone(&files);
        s.on_add_files(move || f.set(f.get() + 1));
        let d = Rc::clone(&folders);
        s.on_add_folder(move || d.set(d.get() + 1));
        (files, folders)
    }

    #[test]
    fn header_buttons_receive_clicks() {
        let w = window();
        let s = w.global::<LibraryState>();
        s.set_total_count(3);
        let (files, folders) = counters(&w);
        click(&w, "Import files\u{2026}");
        assert_eq!((files.get(), folders.get()), (1, 0));
        click(&w, "Import folder\u{2026}");
        assert_eq!((files.get(), folders.get()), (1, 1));
    }

    #[test]
    fn empty_state_actions_call_the_import_callbacks() {
        let w = window();
        let s = w.global::<LibraryState>();
        s.set_total_count(0);
        let (files, folders) = counters(&w);
        let buttons: Vec<_> = ElementHandle::find_by_accessible_label(&w, "Import folder\u{2026}")
            .chain(ElementHandle::find_by_accessible_label(
                &w,
                "Import files\u{2026}",
            ))
            .collect();
        assert!(
            buttons.len() >= 4,
            "header and empty state: {}",
            buttons.len()
        );
        // The empty state's buttons come last in the tree.
        let folder_action = &buttons[1];
        let files_action = &buttons[buttons.len() - 1];
        for b in [folder_action, files_action] {
            let at = centre(b);
            w.window()
                .dispatch_event(WindowEvent::PointerMoved { position: at });
            w.window().dispatch_event(WindowEvent::PointerPressed {
                position: at,
                button: PointerEventButton::Left,
            });
            w.window().dispatch_event(WindowEvent::PointerReleased {
                position: at,
                button: PointerEventButton::Left,
            });
        }
        assert_eq!((files.get(), folders.get()), (1, 1));
    }
}

// #23 folder delete (ST-15)

mod folder_delete {
    use std::cell::Cell;
    use std::rc::Rc;

    use i_slint_backend_testing::ElementHandle;
    use slint::ComponentHandle;
    use slint::platform::Key;

    use crate::support::*;
    use crate::ui::{LibraryState, MainWindow};

    fn open(w: &MainWindow) {
        let s = w.global::<LibraryState>();
        s.set_confirm_delete_name("Italy 2026".into());
        s.set_confirm_delete_count(128);
        s.set_confirm_delete_folder(4);
    }

    /// Counts of (accepted, dismissed).
    fn count_calls(w: &MainWindow) -> (Rc<Cell<u32>>, Rc<Cell<u32>>) {
        let (yes, no) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(0)));
        let s = w.global::<LibraryState>();
        let y = yes.clone();
        s.on_confirm_delete_folder_accepted(move || y.set(y.get() + 1));
        let n = no.clone();
        s.on_confirm_delete_folder_dismissed(move || n.set(n.get() + 1));
        (yes, no)
    }

    fn find(w: &MainWindow, label: &str) -> Option<ElementHandle> {
        ElementHandle::find_by_accessible_label(w, label).next()
    }

    #[test]
    fn the_delete_folder_dialog_names_the_folder_and_count() {
        let w = window();
        assert!(find(&w, "Delete folder \"Italy 2026\"?").is_none());
        open(&w);
        assert!(find(&w, "Delete folder \"Italy 2026\"?").is_some());
        assert!(
            find(
                &w,
                "128 items in this folder and its subfolders are removed from the library. The files on disk are not deleted."
            )
            .is_some()
        );
        let s = w.global::<LibraryState>();
        s.set_confirm_delete_count(1);
        assert!(find(&w, "1 item in this folder or its subfolders is removed from the library. The file on disk is not deleted.").is_some());
        s.set_confirm_delete_count(0);
        assert!(
            find(
                &w,
                "The folder and its empty subfolders are removed from the library."
            )
            .is_some()
        );
    }

    #[test]
    fn delete_and_cancel_call_their_callbacks() {
        let w = window();
        let (yes, no) = count_calls(&w);
        open(&w);
        let delete = only(
            ElementHandle::find_by_accessible_label(&w, "Delete"),
            "Delete button",
        );
        delete.invoke_accessible_default_action();
        assert_eq!((yes.get(), no.get()), (1, 0));
        let cancel = only(
            ElementHandle::find_by_accessible_label(&w, "Cancel"),
            "Cancel button",
        );
        cancel.invoke_accessible_default_action();
        assert_eq!((yes.get(), no.get()), (1, 1));
    }

    #[test]
    fn escape_cancels() {
        let w = window();
        let (yes, no) = count_calls(&w);
        open(&w);
        press_key(&w, Key::Escape);
        assert_eq!((yes.get(), no.get()), (0, 1));
    }

    #[test]
    fn return_deletes() {
        let w = window();
        let (yes, no) = count_calls(&w);
        open(&w);
        press_key(&w, Key::Return);
        assert_eq!((yes.get(), no.get()), (1, 0));
    }

    /// #23: after the dialog closes, the arrow keys reach the grid again.
    #[test]
    fn rust_returns_the_focus_to_the_grid() {
        let w = window();
        let s = w.global::<LibraryState>();
        let moved = Rc::new(Cell::new(0));
        let m = moved.clone();
        s.on_grid_navigate(move |_, _, _| m.set(m.get() + 1));
        // Focus sits on a dialog button, as after the confirmation.
        open(&w);
        press_key(&w, Key::RightArrow);
        s.set_confirm_delete_folder(-1);
        let before = moved.get();
        s.set_grid_focus_token(s.get_grid_focus_token() + 1);
        press_key(&w, Key::RightArrow);
        assert_eq!(moved.get(), before + 1, "the grid took the arrow key");
    }
}

// #30 sharpness filter and sort (ST-22)
mod sharpness_controls {
    use std::cell::RefCell;
    use std::rc::Rc;

    use i_slint_backend_testing::ElementHandle;
    use slint::ComponentHandle;
    use slint::platform::{PointerEventButton, WindowEvent};

    use crate::support::*;
    use crate::ui::{LibraryState, MainWindow};

    fn click(w: &MainWindow, label: &str) {
        let e = only(ElementHandle::find_by_accessible_label(w, label), label);
        let at = centre(&e);
        w.window()
            .dispatch_event(WindowEvent::PointerMoved { position: at });
        w.window().dispatch_event(WindowEvent::PointerPressed {
            position: at,
            button: PointerEventButton::Left,
        });
        w.window().dispatch_event(WindowEvent::PointerReleased {
            position: at,
            button: PointerEventButton::Left,
        });
    }

    fn record(w: &MainWindow) -> Rc<RefCell<Vec<bool>>> {
        let calls = Rc::new(RefCell::new(Vec::new()));
        let c = Rc::clone(&calls);
        w.global::<LibraryState>()
            .on_blurry_toggled(move |on| c.borrow_mut().push(on));
        calls
    }

    #[test]
    fn the_toggle_reports_its_state() {
        let w = window();
        w.global::<LibraryState>().set_total_count(3);
        let calls = record(&w);
        click(&w, "Blurry only");
        assert_eq!(*calls.borrow(), vec![true]);
        assert!(w.global::<LibraryState>().get_blurry_only());
        click(&w, "Showing only blurry photos. Click to show all");
        assert_eq!(*calls.borrow(), vec![true, false]);
    }

    #[test]
    fn clear_all_switches_the_filter_off() {
        let w = window();
        let s = w.global::<LibraryState>();
        s.set_total_count(3);
        s.set_searching(true);
        s.set_blurry_only(true);
        let calls = record(&w);
        click(&w, "Clear search and filters");
        assert_eq!(*calls.borrow(), vec![false]);
        assert!(!w.global::<LibraryState>().get_blurry_only());
    }

    #[test]
    fn the_sort_menu_offers_sharpness() {
        let w = window();
        // Grid mode: no column header carries the word, only the menu can.
        assert_eq!(
            ElementHandle::find_by_accessible_label(&w, "Sharpness").count(),
            0
        );
        click(&w, "Sort by");
        assert_eq!(
            ElementHandle::find_by_accessible_label(&w, "Sharpness").count(),
            1
        );
    }
}
