//! Monitor zoom (#33): slider, Fit, Alt + wheel; the zoom is never changed
//! by anything else.

use std::cell::RefCell;
use std::rc::Rc;

use i_slint_backend_testing::ElementHandle;
use slint::platform::{Key, PointerEventButton, WindowEvent};
use slint::{ComponentHandle, LogicalPosition, ModelRc, SharedString, VecModel};

use crate::support::{centre, only, window};
use crate::ui::{EditorState, MainWindow, TransformPoint, TransformView};

/// The test window has no Rust wiring: bind the pure step like the app does
/// (`editor_view::monitor::wheel_zoom`, unit-tested in the app crate).
fn bind_wheel(w: &MainWindow) {
    w.global::<EditorState>()
        .on_monitor_wheel_zoom(|z, d| (z * 1.0025_f32.powf(d)).clamp(0.1, 1.0));
}

fn fit_button(w: &MainWindow) -> ElementHandle {
    only(ElementHandle::find_by_accessible_label(w, "Fit"), "Fit")
}

fn slider(w: &MainWindow) -> ElementHandle {
    only(
        ElementHandle::find_by_accessible_label(w, "Monitor zoom"),
        "monitor zoom slider",
    )
}

/// A point well inside the preview panel (not over a button).
fn over_monitor(w: &MainWindow) -> LogicalPosition {
    let s = w.window().size().to_logical(w.window().scale_factor());
    LogicalPosition::new(s.width * 0.4, s.height * 0.35)
}

fn wheel(w: &MainWindow, at: LogicalPosition, alt: bool, dy: f32) {
    w.window()
        .dispatch_event(WindowEvent::PointerMoved { position: at });
    let key: SharedString = Key::Alt.into();
    if alt {
        w.window()
            .dispatch_event(WindowEvent::KeyPressed { text: key.clone() });
    }
    w.window().dispatch_event(WindowEvent::PointerScrolled {
        position: at,
        delta_x: 0.0,
        delta_y: dy,
    });
    if alt {
        w.window()
            .dispatch_event(WindowEvent::KeyReleased { text: key });
    }
}

#[test]
fn the_zoom_starts_at_fit_and_fit_is_disabled() {
    let w = window();
    assert_eq!(w.global::<EditorState>().get_monitor_zoom(), 1.0);
    assert!(!fit_button(&w).accessible_enabled().unwrap_or(true));
}

#[test]
fn fit_resets_the_zoom() {
    let w = window();
    let s = w.global::<EditorState>();
    s.set_monitor_zoom(0.4);
    fit_button(&w).invoke_accessible_default_action();
    assert_eq!(s.get_monitor_zoom(), 1.0);
}

#[test]
fn the_slider_sets_the_zoom() {
    let w = window();
    let s = w.global::<EditorState>();
    let sl = slider(&w);
    let (p, size) = (sl.absolute_position(), sl.size());
    let y = p.y + size.height / 2.0;
    // Press near the left end of the track.
    let at = LogicalPosition::new(p.x + size.width * 0.3, y);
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
    let z = s.get_monitor_zoom();
    assert!(z > 0.1 && z < 0.6, "{z}");
}

#[test]
fn alt_wheel_zooms_and_a_plain_wheel_does_not() {
    let w = window();
    bind_wheel(&w);
    let s = w.global::<EditorState>();
    let at = over_monitor(&w);
    wheel(&w, at, false, -120.0);
    assert_eq!(s.get_monitor_zoom(), 1.0, "no Alt, no zoom");
    wheel(&w, at, true, -120.0);
    let out = s.get_monitor_zoom();
    assert!(out < 1.0, "zoomed out: {out}");
    wheel(&w, at, true, 40.0);
    assert!(
        s.get_monitor_zoom() > out,
        "zoomed back in {out} {}",
        s.get_monitor_zoom()
    );
    wheel(&w, at, true, -100_000.0);
    assert!((s.get_monitor_zoom() - 0.1).abs() < 1e-6, "clamped at 10 %");
}

#[test]
fn alt_wheel_also_works_in_transform_mode() {
    let w = window();
    bind_wheel(&w);
    let s = w.global::<EditorState>();
    s.set_frame_aspect(2.0);
    s.set_transform_available(true);
    s.set_transform_mode(true);
    wheel(&w, over_monitor(&w), true, -120.0);
    assert!(s.get_monitor_zoom() < 1.0);
    // A plain wheel in the mode neither zooms nor throws.
    let z = s.get_monitor_zoom();
    wheel(&w, over_monitor(&w), false, -120.0);
    assert_eq!(s.get_monitor_zoom(), z);
}

#[test]
fn transform_mode_and_drags_leave_the_zoom_alone() {
    let w = window();
    let s = w.global::<EditorState>();
    s.set_monitor_zoom(0.3);
    s.set_frame_aspect(2.0);
    s.set_transform_available(true);
    s.set_transform_mode(true);
    let o = only(
        ElementHandle::find_by_accessible_label(&w, "Picture transform handles"),
        "overlay",
    );
    let c = centre(&o);
    w.window()
        .dispatch_event(WindowEvent::PointerMoved { position: c });
    w.window().dispatch_event(WindowEvent::PointerPressed {
        position: c,
        button: PointerEventButton::Left,
    });
    let to = LogicalPosition::new(c.x + 30.0, c.y + 5.0);
    w.window()
        .dispatch_event(WindowEvent::PointerMoved { position: to });
    w.window().dispatch_event(WindowEvent::PointerReleased {
        position: to,
        button: PointerEventButton::Left,
    });
    s.set_transform_mode(false);
    s.set_transform_mode(true);
    assert_eq!(s.get_monitor_zoom(), 0.3);
}

#[test]
fn at_25_percent_all_handles_of_a_300_percent_photo_are_inside_the_panel() {
    let w = window();
    let s = w.global::<EditorState>();
    s.set_frame_aspect(2.0);
    s.set_monitor_zoom(0.25);
    // A photo at 300 %: its handles lie at -1..2 of the frame in both axes.
    let pt = |x, y| TransformPoint { x, y };
    let corners = vec![pt(-1.0, -1.0), pt(2.0, -1.0), pt(2.0, 2.0), pt(-1.0, 2.0)];
    let edges = vec![pt(0.5, -1.0), pt(2.0, 0.5), pt(0.5, 2.0), pt(-1.0, 0.5)];
    let knob = pt(0.5, -1.3);
    s.set_transform_view(TransformView {
        corners: ModelRc::new(VecModel::from(corners.clone())),
        edges: ModelRc::new(VecModel::from(edges.clone())),
        knob: knob.clone(),
        centre: pt(0.5, 0.5),
        angle: 0.0,
        guide_x: false,
        guide_y: false,
        cell_x: 0.0,
        cell_y: 0.0,
        cell_w: 1.0,
        cell_h: 1.0,
        cell_mode: false,
    });
    s.set_transform_available(true);
    s.set_transform_mode(true);
    let o = only(
        ElementHandle::find_by_accessible_label(&w, "Picture transform handles"),
        "overlay",
    );
    let (origin, size) = (o.absolute_position(), o.size());
    let events = Rc::new(RefCell::new(Vec::<(i32, f32, f32)>::new()));
    let e = Rc::clone(&events);
    s.on_transform_pointer(move |k, x, y, _| e.borrow_mut().push((k, x, y)));
    // Frame box: Fit is the frame that fits (panel - 2 * 16 px), times 0.25.
    let fit_w = (size.width - 32.0).min((size.height - 32.0) * 2.0);
    let (pw, ph) = (fit_w * 0.25, fit_w * 0.25 / 2.0);
    let (px, py) = ((size.width - pw) / 2.0, (size.height - ph) / 2.0);
    for h in corners.iter().chain(edges.iter()).chain([&knob]) {
        let (x, y) = (px + h.x * pw, py + h.y * ph);
        assert!(
            x >= 0.0 && x <= size.width && y >= 0.0 && y <= size.height,
            "({x}, {y}) in {size:?}"
        );
        events.borrow_mut().clear();
        let at = LogicalPosition::new(origin.x + x, origin.y + y);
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
        let ev = events.borrow();
        assert_eq!(ev.first().map(|e| e.0), Some(0), "press at ({x}, {y})");
        assert!(
            (ev[0].1 - h.x).abs() < 0.02 && (ev[0].2 - h.y).abs() < 0.02,
            "{ev:?} vs ({}, {})",
            h.x,
            h.y
        );
    }
}
