//! Helpers shared by the UI test files: a shown window, element lookup,
//! typing and a long timeline.

use i_slint_backend_testing::ElementHandle;
use slint::platform::{Key, WindowEvent};
use slint::{ComponentHandle, LogicalPosition, ModelRc, SharedString, VecModel};

use crate::ui::{EditorState, MainWindow, TimelineClip};

pub(crate) fn window() -> MainWindow {
    i_slint_backend_testing::init_no_event_loop();
    let w = MainWindow::new().unwrap();
    // The tests find elements by their English labels, whatever the
    // machine's language (needs a created component).
    slint::select_bundled_translation("en").unwrap();
    w.window().set_size(slint::LogicalSize::new(1400.0, 860.0));
    w.show().unwrap();
    w
}

pub(crate) fn only(mut it: impl Iterator<Item = ElementHandle>, what: &str) -> ElementHandle {
    it.next().unwrap_or_else(|| panic!("{what} not found"))
}

pub(crate) fn centre(e: &ElementHandle) -> LogicalPosition {
    let p = e.absolute_position();
    let s = e.size();
    LogicalPosition::new(p.x + s.width / 2.0, p.y + s.height / 2.0)
}

pub(crate) fn type_text(w: &MainWindow, text: &str) {
    for c in text.chars() {
        let s = SharedString::from(c.to_string());
        w.window()
            .dispatch_event(WindowEvent::KeyPressed { text: s.clone() });
        w.window()
            .dispatch_event(WindowEvent::KeyReleased { text: s });
    }
}

pub(crate) fn press_key(w: &impl ComponentHandle, key: Key) {
    let s: SharedString = key.into();
    w.window()
        .dispatch_event(WindowEvent::KeyPressed { text: s.clone() });
    w.window()
        .dispatch_event(WindowEvent::KeyReleased { text: s });
}

/// Twenty wide clips: far more than the strip shows, so it could scroll.
pub(crate) fn many_clips(s: &EditorState) {
    let clips: Vec<TimelineClip> = (0..20)
        .map(|i| TimelineClip {
            index: i,
            id: format!("c{i}").into(),
            title: format!("Clip {i}").into(),
            x: 8.0 + i as f32 * 200.0,
            width: 196.0,
            duration_text: "5.0 s".into(),
            sharpness: -1,
            ..Default::default()
        })
        .collect();
    s.set_clips(ModelRc::new(VecModel::from(clips)));
    s.set_clip_count(20);
    s.set_strip_width(4_010.0);
}
