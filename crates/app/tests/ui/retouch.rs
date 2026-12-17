//! The Remove objects window against real pointer and key events.

use std::cell::RefCell;
use std::rc::Rc;

use i_slint_backend_testing::{AccessibleRole, ElementHandle};
use slint::platform::{Key, PointerEventButton, WindowEvent};
use slint::{ComponentHandle, LogicalPosition};

use crate::support::press_key;
use crate::ui::RetouchWindow;

type Log = Rc<RefCell<Vec<String>>>;

/// A shown window with every callback logged by name.
fn window() -> (RetouchWindow, Log, impl Fn(f32, f32) -> LogicalPosition) {
    i_slint_backend_testing::init_no_event_loop();
    let w = RetouchWindow::new().unwrap();
    slint::select_bundled_translation("en").unwrap();
    w.window().set_size(slint::LogicalSize::new(760.0, 680.0));
    w.set_aspect(1.5);
    w.set_has_image(true);
    w.set_can_remove(true);
    w.set_has_strokes(true);
    w.show().unwrap();
    let log: Log = Rc::new(RefCell::new(Vec::new()));
    macro_rules! logged {
        ($on:ident, $name:literal) => {{
            let l = Rc::clone(&log);
            w.$on(move || l.borrow_mut().push($name.into()));
        }};
    }
    logged!(on_remove, "remove");
    logged!(on_keep, "keep");
    logged!(on_try_again, "try-again");
    logged!(on_cancel, "cancel");
    logged!(on_done, "done");
    logged!(on_clear, "clear");
    logged!(on_undo_stroke, "undo");
    let l = Rc::clone(&log);
    w.on_brush_scaled(move |f| l.borrow_mut().push(format!("scale {f:.2}")));
    let l = Rc::clone(&log);
    w.on_retouch_pointer(move |k, x, y| l.borrow_mut().push(format!("pointer {k} {x:.2} {y:.2}")));
    let canvas = canvas(&w);
    let p = canvas.absolute_position();
    let size = canvas.size();
    let pic_w = size.width.min(size.height * 1.5);
    let pic_h = pic_w / 1.5;
    let (px, py) = (
        p.x + (size.width - pic_w) / 2.0,
        p.y + (size.height - pic_h) / 2.0,
    );
    (w, log, move |fx, fy| {
        LogicalPosition::new(px + fx * pic_w, py + fy * pic_h)
    })
}

fn canvas(w: &RetouchWindow) -> ElementHandle {
    ElementHandle::find_by_accessible_label(w, "Photo – brush over what should be removed")
        .find(|e| e.accessible_role() == Some(AccessibleRole::Groupbox))
        .expect("canvas")
}

fn buttons(w: &RetouchWindow) -> Vec<String> {
    let mut names: Vec<String> = ["Done", "Remove", "Cancel", "Try again", "Keep", "Clear"]
        .into_iter()
        .filter(|l| {
            ElementHandle::find_by_accessible_label(w, l)
                .any(|e| e.accessible_role() == Some(AccessibleRole::Button))
        })
        .map(String::from)
        .collect();
    names.sort();
    names
}

fn press(w: &RetouchWindow, pos: LogicalPosition) {
    w.window()
        .dispatch_event(WindowEvent::PointerMoved { position: pos });
    w.window().dispatch_event(WindowEvent::PointerPressed {
        position: pos,
        button: PointerEventButton::Left,
    });
}

#[test]
fn the_canvas_reports_strokes_as_photo_fractions() {
    let (w, log, at) = window();
    press(&w, at(0.25, 0.5));
    w.window().dispatch_event(WindowEvent::PointerMoved {
        position: at(0.4, 0.6),
    });
    w.window().dispatch_event(WindowEvent::PointerReleased {
        position: at(0.4, 0.6),
        button: PointerEventButton::Left,
    });
    let l = log.borrow();
    assert!(l.iter().any(|e| e == "pointer 0 0.25 0.50"), "{l:?}");
    assert!(l.iter().any(|e| e == "pointer 1 0.40 0.60"), "{l:?}");
    assert!(l.iter().any(|e| e.starts_with("pointer 2 ")), "{l:?}");
}

#[test]
fn hover_is_reported_without_a_press() {
    let (w, log, at) = window();
    w.window().dispatch_event(WindowEvent::PointerMoved {
        position: at(0.5, 0.5),
    });
    assert!(log.borrow().iter().any(|e| e.starts_with("pointer 3 ")));
}

#[test]
fn a_canvas_that_is_not_active_takes_no_strokes() {
    let (w, log, at) = window();
    w.set_phase(1);
    press(&w, at(0.5, 0.5));
    assert!(!log.borrow().iter().any(|e| e.starts_with("pointer 0")));
}

#[test]
fn every_phase_offers_its_named_buttons() {
    let (w, ..) = window();
    assert_eq!(buttons(&w), ["Clear", "Done", "Remove"]);
    w.set_phase(1);
    assert_eq!(buttons(&w), ["Cancel", "Clear"]);
    w.set_phase(2);
    assert_eq!(buttons(&w), ["Clear", "Keep", "Try again"]);
    w.set_phase(3);
    assert_eq!(buttons(&w), ["Clear", "Done"]);
    w.set_phase(4);
    w.set_fail_kind(1);
    assert_eq!(buttons(&w), ["Clear", "Done", "Remove"]);
}

#[test]
fn return_removes_while_brushing_and_keeps_in_the_preview() {
    let (w, log, _) = window();
    press_key(&w, Key::Return);
    w.set_phase(2);
    press_key(&w, Key::Return);
    assert_eq!(*log.borrow(), ["remove", "keep"]);
}

#[test]
fn return_does_nothing_without_strokes() {
    let (w, log, _) = window();
    w.set_can_remove(false);
    press_key(&w, Key::Return);
    assert!(log.borrow().is_empty());
}

#[test]
fn escape_cancels_a_running_removal_and_otherwise_closes() {
    let (w, log, _) = window();
    w.set_phase(1);
    press_key(&w, Key::Escape);
    w.set_phase(0);
    press_key(&w, Key::Escape);
    assert_eq!(*log.borrow(), ["cancel", "done"]);
}

#[test]
fn bracket_keys_scale_the_brush() {
    let (w, log, _) = window();
    for c in ['[', ']'] {
        let s = slint::SharedString::from(c.to_string());
        w.window()
            .dispatch_event(WindowEvent::KeyPressed { text: s.clone() });
        w.window()
            .dispatch_event(WindowEvent::KeyReleased { text: s });
    }
    assert_eq!(*log.borrow(), ["scale 0.80", "scale 1.25"]);
}

#[test]
fn the_failure_text_follows_the_kind() {
    let (w, ..) = window();
    w.set_phase(4);
    w.set_fail_kind(2);
    assert_eq!(
        w.get_fail_text(),
        "Object removal is not available in this installation."
    );
    assert!(
        ElementHandle::find_by_accessible_label(
            &w,
            "Object removal is not available in this installation."
        )
        .count()
            > 0
    );
}
