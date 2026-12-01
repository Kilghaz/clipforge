//! Timeline navigation tests, #25: scrollbar, zoom around the playhead,
//! wheel and trackpad steps, revealing the playhead.

use i_slint_backend_testing::ElementHandle;
use slint::platform::{PointerEventButton, WindowEvent};
use slint::{ComponentHandle, LogicalPosition};

use crate::support::*;
use crate::ui;
use ui::{EditorPage, EditorState, MainWindow};

/// Pixels of slack for "same place on screen".
const EPS: f32 = 1.5;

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
fn follow_zoom(s: &EditorState<'_>) {
    let sh = s.as_weak();
    let (strip0, pps0) = (s.get_strip_width(), s.get_pixels_per_second());
    let state = std::rc::Rc::new(std::cell::Cell::new((strip0, pps0)));
    s.on_zoom_changed(move |pps| {
        let Some(s) = sh.upgrade() else { return };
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

fn first_clip(w: &impl ComponentHandle) -> ElementHandle {
    only(
        ElementHandle::find_by_accessible_label(w, "Clip 1, 5.0 s"),
        "clip",
    )
}

/// Scrolls the view right by wheel notches until it shows `x` or more.
fn scroll_view_to(w: &MainWindow, x: f32) {
    let s = w.global::<EditorState>();
    let clip = first_clip(w);
    let mut guard = 0;
    while s.get_view_x() < x && guard < 200 {
        clip.scroll(0.0, -60.0);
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
    assert!(s.get_view_x() > 500.0, "thumb drag moved the view: {}", s.get_view_x());
    let after_drag = s.get_view_x();
    release(&w, LogicalPosition::new(from.x + 200.0, y));
    assert_eq!(s.get_view_x(), after_drag, "releasing a drag does not page");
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
        (s.get_view_x() - size.width).abs() <= EPS,
        "one page: {} vs {}",
        s.get_view_x(),
        size.width
    );
}

#[test]
fn zooming_with_the_slider_keeps_the_playhead_in_place() {
    let w = window();
    let s = w.global::<EditorState>();
    many_clips(&s);
    follow_zoom(&s);
    scroll_view_to(&w, 600.0);
    let before = 300.0;
    s.set_playhead_x(s.get_view_x() + before);
    zoom_slider_to(&w, 80.0);
    assert!((s.get_pixels_per_second() - 80.0).abs() < 0.01);
    assert!(s.get_view_x() > 0.0, "did not jump to the start");
    let after = s.get_playhead_x() - s.get_view_x();
    assert!((after - before).abs() <= EPS, "{after} vs {before}");
}

#[test]
fn zooming_with_the_menu_keeps_the_playhead_in_place() {
    // The View menu calls EditorPage.zoom-by.
    i_slint_backend_testing::init_no_event_loop();
    let page = EditorPage::new().unwrap();
    page.window().set_size(slint::LogicalSize::new(1400.0, 860.0));
    page.show().unwrap();
    let s = page.global::<EditorState>();
    many_clips(&s);
    follow_zoom(&s);
    // Scroll with the wheel, then put the playhead 300 px into the view.
    let clip = first_clip(&page);
    for _ in 0..6 {
        clip.scroll(0.0, -60.0);
    }
    assert!(s.get_view_x() > 0.0);
    s.set_playhead_x(s.get_view_x() + 300.0);
    page.invoke_zoom_by(1.5);
    assert!(s.get_view_x() > 0.0, "did not jump to the start");
    let after = s.get_playhead_x() - s.get_view_x();
    assert!((after - 300.0).abs() <= EPS, "{after}");
    page.invoke_zoom_by(1.0 / 1.5);
    let after = s.get_playhead_x() - s.get_view_x();
    assert!((after - 300.0).abs() <= EPS, "{after}");
}

#[test]
fn zooming_with_the_playhead_off_screen_centres_it() {
    let w = window();
    let s = w.global::<EditorState>();
    many_clips(&s);
    follow_zoom(&s);
    s.set_playhead_x(2_000.0);
    assert_eq!(s.get_view_x(), 0.0);
    zoom_slider_to(&w, 60.0);
    let screen = s.get_playhead_x() - s.get_view_x();
    let half = view_width(&w) / 2.0;
    assert!((screen - half).abs() <= EPS, "{screen} vs {half}");
}

#[test]
fn zoom_to_fit_shows_everything() {
    i_slint_backend_testing::init_no_event_loop();
    let page = EditorPage::new().unwrap();
    page.window().set_size(slint::LogicalSize::new(1400.0, 860.0));
    page.show().unwrap();
    let s = page.global::<EditorState>();
    many_clips(&s);
    follow_zoom(&s);
    let clip = first_clip(&page);
    for _ in 0..5 {
        clip.scroll(0.0, -60.0);
    }
    assert!(s.get_view_x() > 0.0);
    page.invoke_zoom_to_fit();
    assert_eq!(s.get_view_x(), 0.0);
    assert!(s.get_strip_width() <= view_width(&page), "the whole show fits");
}

#[test]
fn a_wheel_notch_moves_a_share_of_the_view() {
    let w = window();
    let s = w.global::<EditorState>();
    many_clips(&s);
    follow_zoom(&s);
    let clip = first_clip(&w);
    let width = view_width(&w);
    let b = s.get_view_x();
    clip.scroll(0.0, -60.0);
    let step = s.get_view_x() - b;
    assert!((step - 0.15 * width).abs() <= EPS, "{step} vs {}", 0.15 * width);
    // Another zoom level: the same share of the view.
    zoom_slider_to(&w, 20.0);
    let width = view_width(&w);
    let b = s.get_view_x();
    first_clip(&w).scroll(0.0, -60.0);
    let step = s.get_view_x() - b;
    assert!((step - 0.15 * width).abs() <= EPS, "{step} vs {}", 0.15 * width);
}

#[test]
fn a_trackpad_moves_one_to_one() {
    let w = window();
    let s = w.global::<EditorState>();
    many_clips(&s);
    let clip = first_clip(&w);
    clip.scroll(0.0, -7.0);
    assert!((s.get_view_x() - 7.0).abs() <= 0.01, "{}", s.get_view_x());
}

#[test]
fn reveal_playhead_scrolls_to_the_end() {
    i_slint_backend_testing::init_no_event_loop();
    let page = EditorPage::new().unwrap();
    page.window().set_size(slint::LogicalSize::new(1400.0, 860.0));
    page.show().unwrap();
    let s = page.global::<EditorState>();
    many_clips(&s);
    s.set_playhead_x(4_000.0);
    assert_eq!(s.get_view_x(), 0.0);
    page.invoke_reveal_playhead();
    let width = view_width(&page);
    let screen = s.get_playhead_x() - s.get_view_x();
    assert!(screen >= 0.0 && screen <= width, "inside the view: {screen}");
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
    let (left, right) = (s.get_view_x(), s.get_view_x() + width);
    assert!(left <= 3_008.0 && right >= 3_204.0, "{left}..{right}");
}
