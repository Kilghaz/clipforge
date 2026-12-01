//! Timeline navigation tests, #25: scrollbar, zoom around the playhead,
//! wheel and trackpad steps, revealing the playhead.

use i_slint_backend_testing::ElementHandle;
use slint::platform::{PointerEventButton, WindowEvent};
use slint::{ComponentHandle, LogicalPosition};

use crate::support::*;
use crate::ui;
use ui::{EditorState, MainWindow, Shell};

/// Pixels of slack for "same place on screen".
const EPS: f32 = 1.5;

/// The view's left edge; the mirror is a change handler, which runs on the
/// next tick.
fn vx(s: &EditorState<'_>) -> f32 {
    slint::platform::update_timers_and_animations();
    s.get_view_x()
}

fn bar(w: &impl ComponentHandle) -> ElementHandle {
    only(
        ElementHandle::find_by_accessible_label(w, "Timeline position"),
        "scrollbar",
    )
}

fn view_width(w: &impl ComponentHandle) -> f32 {
    bar(w).size().width
}

/// What the Rust side does on `zoom-changed`: the playhead and the strip
/// width follow the new scale.
fn follow_zoom(w: &MainWindow) {
    let s = w.global::<EditorState>();
    let weak = w.as_weak();
    let state = std::rc::Rc::new(std::cell::Cell::new((
        s.get_strip_width(),
        s.get_pixels_per_second(),
    )));
    s.on_zoom_changed(move |pps| {
        let Some(w) = weak.upgrade() else { return };
        let s = w.global::<EditorState>();
        let (strip, old) = state.get();
        let k = pps / old;
        s.set_playhead_x(s.get_playhead_x() * k);
        s.set_strip_width(strip * k);
        state.set((strip * k, pps));
    });
}

fn pointer(w: &impl ComponentHandle, at: LogicalPosition) {
    w.window()
        .dispatch_event(WindowEvent::PointerMoved { position: at });
}

fn press(w: &impl ComponentHandle, at: LogicalPosition) {
    pointer(w, at);
    w.window().dispatch_event(WindowEvent::PointerPressed {
        position: at,
        button: PointerEventButton::Left,
    });
}

fn release(w: &impl ComponentHandle, at: LogicalPosition) {
    w.window().dispatch_event(WindowEvent::PointerReleased {
        position: at,
        button: PointerEventButton::Left,
    });
}

/// A wheel or trackpad step over an empty part of the lanes.
fn wheel(w: &impl ComponentHandle, dy: f32) {
    let b = bar(w);
    let (p, size) = (b.absolute_position(), b.size());
    let at = LogicalPosition::new(p.x + size.width / 2.0, p.y - 4.0);
    pointer(w, at);
    w.window().dispatch_event(WindowEvent::PointerScrolled {
        position: at,
        delta_x: 0.0,
        delta_y: dy,
    });
}

/// Scrolls the view right by wheel notches until it shows `x` or more.
fn scroll_view_to(w: &MainWindow, x: f32) {
    let s = w.global::<EditorState>();
    let mut guard = 0;
    while vx(&s) < x && guard < 200 {
        wheel(w, -60.0);
        guard += 1;
    }
}

fn zoom_slider_to(w: &MainWindow, pps: f32) {
    let slider = only(
        ElementHandle::find_by_accessible_label(w, "Timeline zoom"),
        "zoom slider",
    );
    slider.set_accessible_value(pps.to_string());
}

// ST-20

#[test]
fn the_scrollbar_is_always_shown() {
    let w = window();
    let s = w.global::<EditorState>();
    // Few clips: the track is there, there is just nothing to scroll.
    assert!(bar(&w).size().width > 100.0, "shown with an empty timeline");
    many_clips(&s);
    assert!(bar(&w).size().width > 100.0, "shown with a long timeline");
}

#[test]
fn dragging_the_scrollbar_thumb_scrolls_the_timeline() {
    let w = window();
    let s = w.global::<EditorState>();
    many_clips(&s);
    let b = bar(&w);
    let (p, size) = (b.absolute_position(), b.size());
    let y = p.y + size.height / 2.0;
    let from = LogicalPosition::new(p.x + 10.0, y);
    press(&w, from);
    pointer(&w, LogicalPosition::new(from.x + 100.0, y));
    pointer(&w, LogicalPosition::new(from.x + 200.0, y));
    assert!(vx(&s) > 500.0, "thumb drag moved the view: {}", vx(&s));
    let after_drag = vx(&s);
    release(&w, LogicalPosition::new(from.x + 200.0, y));
    assert_eq!(vx(&s), after_drag, "releasing a drag does not page");
}

#[test]
fn clicking_the_track_pages_by_one_view() {
    let w = window();
    let s = w.global::<EditorState>();
    many_clips(&s);
    let b = bar(&w);
    let (p, size) = (b.absolute_position(), b.size());
    let at = LogicalPosition::new(p.x + size.width - 10.0, p.y + size.height / 2.0);
    press(&w, at);
    release(&w, at);
    assert!(
        (vx(&s) - size.width).abs() <= EPS,
        "one page: {} vs {}",
        vx(&s),
        size.width
    );
}

#[test]
fn zooming_with_the_slider_keeps_the_playhead_in_place() {
    let w = window();
    let s = w.global::<EditorState>();
    many_clips(&s);
    follow_zoom(&w);
    scroll_view_to(&w, 600.0);
    let before = 300.0;
    s.set_playhead_x(vx(&s) + before);
    zoom_slider_to(&w, 80.0);
    assert!((s.get_pixels_per_second() - 80.0).abs() < 0.01);
    assert!(vx(&s) > 0.0, "did not jump to the start");
    let after = s.get_playhead_x() - vx(&s);
    assert!((after - before).abs() <= EPS, "{after} vs {before}");
}

#[test]
fn zooming_with_the_menu_keeps_the_playhead_in_place() {
    // The View menu calls EditorPage.zoom-by.
    let w = window();
    let s = w.global::<EditorState>();
    many_clips(&s);
    follow_zoom(&w);
    // Scroll with the wheel, then put the playhead 300 px into the view.
    for _ in 0..6 {
        wheel(&w, -60.0);
    }
    assert!(vx(&s) > 0.0);
    s.set_playhead_x(vx(&s) + 300.0);
    w.invoke_editor_zoom_by(1.5);
    assert!(vx(&s) > 0.0, "did not jump to the start");
    let after = s.get_playhead_x() - vx(&s);
    assert!((after - 300.0).abs() <= EPS, "{after}");
    w.invoke_editor_zoom_by(1.0 / 1.5);
    let after = s.get_playhead_x() - vx(&s);
    assert!((after - 300.0).abs() <= EPS, "{after}");
}

#[test]
fn zooming_with_the_playhead_off_screen_centres_it() {
    let w = window();
    let s = w.global::<EditorState>();
    many_clips(&s);
    follow_zoom(&w);
    s.set_playhead_x(2_000.0);
    assert_eq!(vx(&s), 0.0);
    zoom_slider_to(&w, 60.0);
    let screen = s.get_playhead_x() - vx(&s);
    let half = view_width(&w) / 2.0;
    assert!((screen - half).abs() <= EPS, "{screen} vs {half}");
}

#[test]
fn zoom_to_fit_shows_everything() {
    let w = window();
    let s = w.global::<EditorState>();
    many_clips(&s);
    follow_zoom(&w);
    for _ in 0..5 {
        wheel(&w, -60.0);
    }
    assert!(vx(&s) > 0.0);
    w.invoke_editor_zoom_to_fit();
    assert_eq!(vx(&s), 0.0);
    assert!(s.get_strip_width() <= view_width(&w), "the whole show fits");
}

#[test]
fn a_wheel_notch_moves_a_share_of_the_view() {
    let w = window();
    let s = w.global::<EditorState>();
    many_clips(&s);
    follow_zoom(&w);
    let width = view_width(&w);
    let b = vx(&s);
    wheel(&w, -60.0);
    let step = vx(&s) - b;
    assert!(
        (step - 0.15 * width).abs() <= EPS,
        "{step} vs {}",
        0.15 * width
    );
    // Another zoom level: the same share of the view.
    zoom_slider_to(&w, 20.0);
    let width = view_width(&w);
    let b = vx(&s);
    wheel(&w, -60.0);
    let step = vx(&s) - b;
    assert!(
        (step - 0.15 * width).abs() <= EPS,
        "{step} vs {}",
        0.15 * width
    );
}

#[test]
fn a_trackpad_moves_one_to_one() {
    let w = window();
    let s = w.global::<EditorState>();
    many_clips(&s);
    wheel(&w, -7.0);
    assert!((vx(&s) - 7.0).abs() <= 0.01, "{}", vx(&s));
}

#[test]
fn reveal_playhead_scrolls_to_the_end() {
    let w = window();
    let s = w.global::<EditorState>();
    many_clips(&s);
    s.set_playhead_x(4_000.0);
    assert_eq!(vx(&s), 0.0);
    w.invoke_editor_reveal_playhead();
    let width = view_width(&w);
    let screen = s.get_playhead_x() - vx(&s);
    assert!(
        screen >= 0.0 && screen <= width,
        "inside the view: {screen}"
    );
}

#[test]
fn clip_navigation_still_reveals_the_clip() {
    let w = window();
    let s = w.global::<EditorState>();
    many_clips(&s);
    s.set_focus_clip_x(3_008.0);
    s.set_focus_clip_width(196.0);
    s.set_focus_token(1);
    slint::platform::update_timers_and_animations();
    let width = view_width(&w);
    let (left, right) = (vx(&s), vx(&s) + width);
    assert!(left <= 3_008.0 && right >= 3_204.0, "{left}..{right}");
}

// ST-21

/// What the Rust side does on `scrub`: the playhead jumps to the pixel.
fn scrub_follows(w: &MainWindow) -> std::rc::Rc<std::cell::Cell<Option<f32>>> {
    let seen = std::rc::Rc::new(std::cell::Cell::new(None));
    let s = w.global::<EditorState>();
    let weak = w.as_weak();
    let log = seen.clone();
    s.on_scrub(move |x| {
        log.set(Some(x));
        if let Some(w) = weak.upgrade() {
            w.global::<EditorState>().set_playhead_x(x);
        }
    });
    seen
}

fn click_button(w: &MainWindow, label: &str) {
    let b = only(
        ElementHandle::find_by_accessible_label(w, label),
        "transport button",
    );
    b.invoke_accessible_default_action();
}

/// Clicks a clip so the strip has the keyboard focus.
fn focus_strip(w: &MainWindow) {
    let clip = only(
        ElementHandle::find_by_accessible_label(w, "Clip 0, 5.0 s"),
        "clip",
    );
    let at = centre(&clip);
    press(w, at);
    release(w, at);
}

#[test]
fn go_to_end_button_moves_the_playhead_and_reveals_it() {
    let w = window();
    let s = w.global::<EditorState>();
    many_clips(&s);
    let seen = scrub_follows(&w);
    click_button(&w, "Go to end (End)");
    assert_eq!(seen.get(), Some(s.get_strip_width()));
    let screen = s.get_playhead_x() - vx(&s);
    assert!(screen >= 0.0 && screen <= view_width(&w), "{screen}");
    assert!(vx(&s) > 3_000.0, "{}", vx(&s));
}

#[test]
fn go_to_start_button_reveals_the_start() {
    let w = window();
    let s = w.global::<EditorState>();
    many_clips(&s);
    let seen = scrub_follows(&w);
    s.set_playhead_x(4_000.0);
    w.invoke_editor_reveal_playhead();
    assert!(vx(&s) > 3_000.0);
    click_button(&w, "Go to start (Home)");
    assert_eq!(seen.get(), Some(0.0));
    assert!(vx(&s) <= 0.01, "{}", vx(&s));
}

#[test]
fn home_and_end_keys_reveal_the_playhead() {
    let w = window();
    let s = w.global::<EditorState>();
    many_clips(&s);
    let seen = scrub_follows(&w);
    focus_strip(&w);
    press_key(&w, slint::platform::Key::End);
    assert_eq!(seen.get(), Some(s.get_strip_width()));
    assert!(vx(&s) > 3_000.0, "{}", vx(&s));
    press_key(&w, slint::platform::Key::Home);
    assert_eq!(seen.get(), Some(0.0));
    assert!(vx(&s) <= 0.01, "{}", vx(&s));
}

// Slint's text fields do not take Home / End on Apple targets; the editor
// swallows the keys there (inspector wrapper, inline text editor).
#[test]
fn home_in_a_text_field_does_not_move_the_playhead() {
    let w = window();
    // The app sets this at start-up; the editor keys depend on it.
    w.global::<Shell>().set_macos(cfg!(target_os = "macos"));
    let s = w.global::<EditorState>();
    many_clips(&s);
    s.set_trim_visible(true);
    s.set_trim_in_text("1:02.50".into());
    s.set_selected_count(1);
    let seen = scrub_follows(&w);
    // The caption above the field has the same label: take the taller one.
    let field = ElementHandle::find_by_accessible_label(&w, "Start in the video")
        .max_by(|a, b| a.size().height.total_cmp(&b.size().height))
        .expect("trim field");
    let at = centre(&field);
    press(&w, at);
    release(&w, at);
    type_text(&w, "x");
    assert!(s.get_trim_in_text().contains('x'), "the field has focus");
    press_key(&w, slint::platform::Key::LeftArrow);
    press_key(&w, slint::platform::Key::Home);
    assert_eq!(seen.get(), None, "scrub must not fire");
}

#[test]
fn buttons_are_disabled_on_an_empty_timeline() {
    let w = window();
    for label in ["Go to start (Home)", "Go to end (End)"] {
        let b = only(ElementHandle::find_by_accessible_label(&w, label), label);
        assert!(!b.accessible_enabled().unwrap_or(true), "{label}");
    }
}
