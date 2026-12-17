//! Transform mode on the monitor, #27: the overlay reports the pointer in
//! frame fractions, keys nudge and leave, the toggle follows the target.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use i_slint_backend_testing::ElementHandle;
use slint::platform::{Key, PointerEventButton, WindowEvent};
use slint::{ComponentHandle, LogicalPosition};

use crate::support::{centre, many_clips, only, press_key, window};
use crate::ui::{EditorState, MainWindow};

const OVERLAY: &str = "Picture transform handles";

/// A window with the overlay showing (as if one photo were selected).
fn transform_window() -> MainWindow {
    let w = window();
    let s = w.global::<EditorState>();
    s.set_frame_aspect(2.0);
    s.set_transform_available(true);
    s.set_transform_mode(true);
    w
}

fn overlay(w: &MainWindow) -> ElementHandle {
    only(
        ElementHandle::find_by_accessible_label(w, OVERLAY),
        "transform overlay",
    )
}

#[test]
fn the_overlay_reports_pointer_in_frame_fractions() {
    let w = transform_window();
    let events = Rc::new(RefCell::new(Vec::<(i32, f32, f32, bool)>::new()));
    let e = Rc::clone(&events);
    w.global::<EditorState>()
        .on_transform_pointer(move |k, x, y, n| e.borrow_mut().push((k, x, y, n)));
    let c = centre(&overlay(&w));
    w.window()
        .dispatch_event(WindowEvent::PointerMoved { position: c });
    w.window().dispatch_event(WindowEvent::PointerPressed {
        position: c,
        button: PointerEventButton::Left,
    });
    let to = LogicalPosition::new(c.x + 10.0, c.y);
    w.window()
        .dispatch_event(WindowEvent::PointerMoved { position: to });
    w.window().dispatch_event(WindowEvent::PointerReleased {
        position: to,
        button: PointerEventButton::Left,
    });
    let ev = events.borrow();
    let kinds: Vec<i32> = ev.iter().map(|e| e.0).collect();
    assert_eq!(kinds, [0, 1, 2], "{ev:?}");
    assert!(
        (ev[0].1 - 0.5).abs() < 0.02 && (ev[0].2 - 0.5).abs() < 0.02,
        "{ev:?}"
    );
    assert!(ev[1].1 > ev[0].1, "moved right: {ev:?}");
    assert!(!ev[0].3, "no modifier held");
}

#[test]
fn escape_and_return_leave_transform_mode() {
    // One window per test process: the same window serves both keys.
    let w = transform_window();
    let left = Rc::new(Cell::new(0));
    let (l, weak) = (Rc::clone(&left), w.as_weak());
    w.global::<EditorState>().on_set_transform_mode(move |on| {
        assert!(!on);
        l.set(l.get() + 1);
        // Like the app: the mode ends.
        if let Some(w) = weak.upgrade() {
            w.global::<EditorState>().set_transform_mode(false);
        }
    });
    for (n, key) in [Key::Escape, Key::Return].into_iter().enumerate() {
        w.global::<EditorState>().set_transform_mode(true);
        press_key(&w, key);
        assert_eq!(left.get(), n + 1, "{key:?}");
    }
}

#[test]
fn arrows_nudge_and_shift_goes_further() {
    let w = transform_window();
    let nudges = Rc::new(RefCell::new(Vec::new()));
    let n = Rc::clone(&nudges);
    w.global::<EditorState>()
        .on_transform_nudge(move |dx, dy, big| n.borrow_mut().push((dx, dy, big)));
    press_key(&w, Key::LeftArrow);
    press_key(&w, Key::DownArrow);
    w.window().dispatch_event(WindowEvent::KeyPressed {
        text: Key::Shift.into(),
    });
    press_key(&w, Key::RightArrow);
    assert_eq!(nudges.borrow()[..2], [(-1, 0, false), (0, 1, false)]);
    assert_eq!(nudges.borrow()[2], (1, 0, true));
}

#[test]
fn the_toggle_is_disabled_without_a_target() {
    let w = window();
    let s = w.global::<EditorState>();
    let label = "Transform (move, zoom, rotate, crop)";
    let button = only(ElementHandle::find_by_accessible_label(&w, label), "toggle");
    assert_eq!(button.accessible_enabled(), Some(false));
    s.set_transform_available(true);
    assert_eq!(button.accessible_enabled(), Some(true));
    s.set_transform_mode(true);
    assert_eq!(button.accessible_checked(), Some(true));
}

#[test]
fn the_rotate_knob_above_a_full_height_frame_can_be_grabbed() {
    let w = window();
    let s = w.global::<EditorState>();
    // A portrait frame fills the monitor's height: the knob lies above it.
    s.set_frame_aspect(0.5);
    s.set_transform_available(true);
    s.set_transform_mode(true);
    let events = Rc::new(RefCell::new(Vec::<(i32, f32, f32)>::new()));
    let e = Rc::clone(&events);
    s.on_transform_pointer(move |k, x, y, _| e.borrow_mut().push((k, x, y)));
    let o = overlay(&w);
    let p = o.absolute_position();
    let at = LogicalPosition::new(p.x + o.size().width / 2.0, p.y + 6.0);
    w.window()
        .dispatch_event(WindowEvent::PointerMoved { position: at });
    w.window().dispatch_event(WindowEvent::PointerPressed {
        position: at,
        button: PointerEventButton::Left,
    });
    let ev = events.borrow();
    assert_eq!(ev.len(), 1, "{ev:?}");
    assert!(ev[0].2 < 0.0, "above the frame: {ev:?}");
}

#[test]
fn return_and_up_down_reach_the_page_from_the_focused_strip() {
    let w = window();
    let s = w.global::<EditorState>();
    many_clips(&s);
    s.set_frame_aspect(2.0);
    s.set_transform_available(true);
    s.set_transform_mode(true);
    // Tab until the strip has the keyboard focus.
    let entered = Rc::new(Cell::new(false));
    let e = Rc::clone(&entered);
    s.on_strip_focus_entered(move || e.set(true));
    for _ in 0..60 {
        if entered.get() {
            break;
        }
        press_key(&w, Key::Tab);
    }
    assert!(entered.get(), "the strip took the focus");
    let nudges = Rc::new(RefCell::new(Vec::new()));
    let n = Rc::clone(&nudges);
    s.on_transform_nudge(move |dx, dy, big| n.borrow_mut().push((dx, dy, big)));
    let left = Rc::new(Cell::new(0));
    let l = Rc::clone(&left);
    s.on_set_transform_mode(move |on| {
        assert!(!on);
        l.set(l.get() + 1);
    });
    press_key(&w, Key::UpArrow);
    press_key(&w, Key::DownArrow);
    assert_eq!(nudges.borrow()[..], [(0, -1, false), (0, 1, false)]);
    press_key(&w, Key::Return);
    assert_eq!(left.get(), 1, "Return leaves transform mode");
    press_key(&w, Key::Escape);
    assert_eq!(left.get(), 2, "Esc leaves transform mode");
}

/// Presses at `(dx, dy)` from the overlay's top-left and returns what reached Rust.
fn press_at(w: &MainWindow, dx: f32, dy: f32) -> Vec<(i32, f32, f32)> {
    let events = Rc::new(RefCell::new(Vec::<(i32, f32, f32)>::new()));
    let e = Rc::clone(&events);
    w.global::<EditorState>()
        .on_transform_pointer(move |k, x, y, _| e.borrow_mut().push((k, x, y)));
    let p = overlay(w).absolute_position();
    let at = LogicalPosition::new(p.x + dx, p.y + dy);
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
    events.borrow().clone()
}

#[test]
fn the_overlay_fills_the_panel_and_grabs_outside_the_frame() {
    let w = transform_window();
    let size = overlay(&w).size();
    // In the margin, left of the frame, and in the panel corner: both are
    // outside the frame box, both reach Rust as a press with fractions < 0.
    for (dx, dy) in [(4.0, size.height / 2.0), (1.0, 1.0)] {
        let ev = press_at(&w, dx, dy);
        assert_eq!(ev.first().map(|e| e.0), Some(0), "({dx}, {dy}): {ev:?}");
        assert!(ev[0].1 < 0.0, "left of the frame: {ev:?}");
    }
    let ev = press_at(&w, size.width - 1.0, size.height - 1.0);
    assert!(
        ev[0].1 > 1.0 && ev[0].2 > 1.0,
        "beyond bottom right: {ev:?}"
    );
}

#[test]
fn monitor_zoom_shrinks_the_frame_box() {
    let w = transform_window();
    let size = overlay(&w).size();
    let (cx, cy) = (size.width / 2.0, size.height / 2.0);
    let full = press_at(&w, cx + 100.0, cy)[0].1;
    w.global::<EditorState>().set_monitor_zoom(0.5);
    let half = press_at(&w, cx + 100.0, cy)[0].1;
    assert!(
        (half - 2.0 * (full - 0.5) - 0.5).abs() < 0.01,
        "{full} {half}"
    );
}

#[test]
fn without_transform_mode_the_overlay_does_not_exist() {
    let w = window();
    assert!(
        ElementHandle::find_by_accessible_label(&w, OVERLAY)
            .next()
            .is_none()
    );
}

/// Two quick left clicks at `at`.
fn double_click(w: &MainWindow, at: LogicalPosition) {
    w.window()
        .dispatch_event(WindowEvent::PointerMoved { position: at });
    for _ in 0..2 {
        w.window().dispatch_event(WindowEvent::PointerPressed {
            position: at,
            button: PointerEventButton::Left,
        });
        w.window().dispatch_event(WindowEvent::PointerReleased {
            position: at,
            button: PointerEventButton::Left,
        });
    }
}

#[test]
fn double_click_on_the_picture_reports_frame_fractions() {
    let w = transform_window();
    let c = centre(&overlay(&w));
    // Transform mode off: the text overlay's background gets the click.
    w.global::<EditorState>().set_transform_mode(false);
    let got = Rc::new(RefCell::new(Vec::<(f32, f32)>::new()));
    let g = Rc::clone(&got);
    w.global::<EditorState>()
        .on_preview_picture_double_clicked(move |x, y| g.borrow_mut().push((x, y)));
    double_click(&w, c);
    let got = got.borrow();
    assert_eq!(got.len(), 1, "{got:?}");
    assert!(
        (got[0].0 - 0.5).abs() < 0.02 && (got[0].1 - 0.5).abs() < 0.02,
        "{got:?}"
    );
}
