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
