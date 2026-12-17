//! Framing section of the inspector, #26.

use std::cell::Cell;
use std::rc::Rc;

use i_slint_backend_testing::ElementHandle;
use slint::ComponentHandle;

use crate::support::window;
use crate::ui::{EditorState, InspectorSections};

#[test]
fn inspector_shows_crop_area_for_one_photo() {
    let w = window();
    let s = w.global::<EditorState>();
    w.global::<InspectorSections>().set_framing(true);
    s.set_selected_count(1);
    s.set_has_photo_target(true);
    s.set_can_crop_single(true);
    // The section opens with a slide animation.
    i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(500));
    let fired = Rc::new(Cell::new(0));
    let f = Rc::clone(&fired);
    s.on_crop_selected_clip(move || f.set(f.get() + 1));
    let button = ElementHandle::find_by_accessible_label(&w, "Crop area…")
        .next()
        .expect("crop area button");
    // The button's default action is a click (pointer events into the
    // scrolling inspector are held back by its flickable).
    button.invoke_accessible_default_action();
    assert_eq!(fired.get(), 1);

    s.set_can_crop_single(false);
    assert!(
        ElementHandle::find_by_accessible_label(&w, "Crop area…")
            .next()
            .is_none(),
        "hidden when not exactly one photo"
    );
}
