//! UI interaction tests: real pointer and key events against the real
//! window (Slint's headless testing backend), for gestures that unit tests
//! of the view models cannot see — elements rebuilt under the pointer, a
//! scroll view stealing drags, a popup keeping the keyboard.

use std::cell::RefCell;
use std::rc::Rc;

use i_slint_backend_testing::ElementHandle;
use slint::platform::{Key, PointerEventButton, WindowEvent};
use slint::{ComponentHandle, LogicalPosition, Model, ModelRc, SharedString, VecModel};

use crate::support::*;
use crate::ui;
use ui::{
    EditorState, ExportState, ExportWindow, MainWindow, PreviewText, TextBlockView, TimelineClip,
};

#[test]
fn dragging_a_clip_in_a_long_timeline_moves_the_clip_not_the_view() {
    let w = window();
    let s = w.global::<EditorState>();
    many_clips(&s);
    let dragged = Rc::new(RefCell::new(Vec::new()));
    let d = Rc::clone(&dragged);
    s.on_clip_dragged(move |x, _| d.borrow_mut().push(x));
    let clip = only(
        ElementHandle::find_by_accessible_label(&w, "Clip 1, 5.0 s"),
        "clip",
    );
    let before = clip.absolute_position();
    let from = centre(&clip);
    clip.mock_drag(
        LogicalPosition::new(from.x + 150.0, from.y),
        PointerEventButton::Left,
    );
    let xs = dragged.borrow();
    assert!(xs.len() >= 2, "the clip got the drag: {xs:?}");
    assert!(xs.last().unwrap() - xs.first().unwrap() > 100.0, "{xs:?}");
    assert_eq!(clip.absolute_position(), before, "the strip did not scroll");
}

#[test]
fn dragging_a_text_block_or_its_edge_in_a_long_timeline_reaches_the_text() {
    let w = window();
    let s = w.global::<EditorState>();
    many_clips(&s);
    s.set_text_blocks(ModelRc::new(VecModel::from(vec![TextBlockView {
        index: 0,
        x: 300.0,
        width: 300.0,
        row: 0,
        title: "Summer".into(),
        selected: true,
        focused: false,
        drop_target: false,
    }])));
    let events = Rc::new(RefCell::new(Vec::new()));
    let e = Rc::clone(&events);
    s.on_text_lane_pressed(move |_, _, _, code, _, _| {
        e.borrow_mut().push(format!("press {code}"));
    });
    let e = Rc::clone(&events);
    s.on_text_lane_dragged(move |_, _, _| e.borrow_mut().push("move".to_owned()));
    let block = only(
        ElementHandle::find_by_accessible_label(&w, "Summer"),
        "text block",
    );
    let before = block.absolute_position();
    let from = centre(&block);
    block.mock_drag(
        LogicalPosition::new(from.x + 120.0, from.y),
        PointerEventButton::Left,
    );
    assert_eq!(
        block.absolute_position(),
        before,
        "the strip did not scroll"
    );
    // The right edge (8 px grab area) trims.
    let p = block.absolute_position();
    let edge = LogicalPosition::new(p.x + block.size().width - 3.0, from.y);
    w.window()
        .dispatch_event(WindowEvent::PointerMoved { position: edge });
    w.window().dispatch_event(WindowEvent::PointerPressed {
        position: edge,
        button: PointerEventButton::Left,
    });
    for dx in [20.0, 40.0, 60.0] {
        w.window().dispatch_event(WindowEvent::PointerMoved {
            position: LogicalPosition::new(edge.x + dx, edge.y),
        });
    }
    w.window().dispatch_event(WindowEvent::PointerReleased {
        position: LogicalPosition::new(edge.x + 60.0, edge.y),
        button: PointerEventButton::Left,
    });
    let ev = events.borrow();
    let presses: Vec<&String> = ev.iter().filter(|e| e.starts_with("press")).collect();
    assert_eq!(presses, ["press 0", "press 2"], "{ev:?}");
    assert!(ev.iter().filter(|e| *e == "move").count() >= 4, "{ev:?}");
}

#[test]
fn the_text_lane_reports_rows_from_the_lane_area_not_the_block() {
    let w = window();
    let s = w.global::<EditorState>();
    many_clips(&s);
    s.set_text_rows(3);
    let block_at = |row: i32| TextBlockView {
        index: 0,
        x: 300.0,
        width: 300.0,
        row,
        title: "Summer".into(),
        selected: true,
        focused: false,
        drop_target: false,
    };
    let model = Rc::new(VecModel::from(vec![block_at(0)]));
    s.set_text_blocks(ModelRc::from(Rc::clone(&model)));
    let pressed = Rc::new(RefCell::new(Vec::new()));
    let dragged = Rc::new(RefCell::new(Vec::new()));
    let p = Rc::clone(&pressed);
    s.on_text_lane_pressed(move |_, _, _, code, _, row| p.borrow_mut().push((code, row)));
    let d = Rc::clone(&dragged);
    s.on_text_lane_dragged(move |_, row, invert| d.borrow_mut().push((row, invert)));
    let block = only(
        ElementHandle::find_by_accessible_label(&w, "Summer"),
        "text block",
    );
    let from = centre(&block);
    // A body drag, then a drag on the right edge handle.
    for (grab, expected_code) in [(from, 0), (LogicalPosition::new(from.x + 146.0, from.y), 2)] {
        model.set_row_data(0, block_at(0));
        pressed.borrow_mut().clear();
        dragged.borrow_mut().clear();
        w.window()
            .dispatch_event(WindowEvent::PointerMoved { position: grab });
        w.window().dispatch_event(WindowEvent::PointerPressed {
            position: grab,
            button: PointerEventButton::Left,
        });
        for step in 1..=4 {
            w.window().dispatch_event(WindowEvent::PointerMoved {
                position: LogicalPosition::new(grab.x, grab.y + 14.0 * step as f32),
            });
            // Rust moves the block to the row it last got, as the editor does.
            let last = dragged.borrow().last().map_or(0.0, |d: &(f32, bool)| d.0);
            model.set_row_data(0, block_at(last.floor() as i32));
        }
        w.window().dispatch_event(WindowEvent::PointerReleased {
            position: LogicalPosition::new(grab.x, grab.y + 56.0),
            button: PointerEventButton::Left,
        });
        let pressed = pressed.borrow();
        assert_eq!(pressed[0].0, expected_code, "{pressed:?}");
        assert!((0.0..1.0).contains(&pressed[0].1), "{pressed:?}");
        let dragged = dragged.borrow();
        let last = dragged.last().expect("moves").0;
        assert!((2.0..3.0).contains(&last), "{dragged:?}");
        assert!(
            dragged.windows(2).all(|w| w[0].0 <= w[1].0),
            "rows grow with the pointer: {dragged:?}"
        );
        assert!(dragged.iter().all(|d| !d.1), "no modifier: {dragged:?}");
    }
}

#[test]
fn the_wheel_scrolls_a_long_timeline() {
    let w = window();
    let s = w.global::<EditorState>();
    many_clips(&s);
    let clip = only(
        ElementHandle::find_by_accessible_label(&w, "Clip 2, 5.0 s"),
        "clip",
    );
    let before = clip.absolute_position().x;
    // A trackpad step (not a whole wheel line) follows the fingers 1:1.
    clip.scroll(0.0, -100.0);
    let after = clip.absolute_position().x;
    assert!((before - after - 100.0).abs() < 1.0, "{before} → {after}");
}

#[test]
fn alt_and_the_wheel_zoom_the_timeline() {
    let w = window();
    let s = w.global::<EditorState>();
    many_clips(&s);
    let zooms = Rc::new(RefCell::new(Vec::new()));
    let z = zooms.clone();
    s.on_zoom_changed(move |pps| z.borrow_mut().push(pps));
    let before = s.get_pixels_per_second();
    let clip = only(
        ElementHandle::find_by_accessible_label(&w, "Clip 2, 5.0 s"),
        "clip",
    );
    let alt: SharedString = Key::Alt.into();
    w.window()
        .dispatch_event(WindowEvent::KeyPressed { text: alt.clone() });
    clip.scroll(0.0, 120.0);
    w.window()
        .dispatch_event(WindowEvent::KeyReleased { text: alt });
    let after = s.get_pixels_per_second();
    assert!(after > before, "zoomed in: {before} → {after}");
    assert_eq!(zooms.borrow().last().copied(), Some(after));
}

#[test]
fn a_corner_handle_resizes_even_while_the_box_changes() {
    let w = window();
    let s = w.global::<EditorState>();
    s.set_frame_aspect(16.0 / 9.0);
    s.set_text_selected_count(1);
    let model = Rc::new(VecModel::from(vec![PreviewText {
        index: 0,
        x: 0.3,
        y: 0.4,
        width: 0.4,
        height: 0.1,
        selected: true,
    }]));
    s.set_preview_texts(ModelRc::from(Rc::clone(&model)));
    let events = Rc::new(RefCell::new(Vec::new()));
    let e = Rc::clone(&events);
    s.on_preview_text_pressed(move |i, code, _, _| {
        e.borrow_mut().push(format!("press {i} {code}"))
    });
    // Like the app: every move changes the box, which rebuilt the handles.
    let (e, m) = (Rc::clone(&events), Rc::clone(&model));
    s.on_preview_text_dragged(move |nx, _| {
        e.borrow_mut().push("move".into());
        let mut row = m.row_data(0).unwrap();
        row.width = (nx - row.x).max(0.05);
        m.set_row_data(0, row);
    });
    let handles: Vec<ElementHandle> =
        ElementHandle::find_by_accessible_label(&w, "Resize text").collect();
    assert_eq!(handles.len(), 4, "four corner handles");
    let bottom_right = handles
        .iter()
        .max_by(|a, b| {
            let (pa, pb) = (centre(a), centre(b));
            (pa.x + pa.y).total_cmp(&(pb.x + pb.y))
        })
        .unwrap();
    let from = centre(bottom_right);
    bottom_right.mock_drag(
        LogicalPosition::new(from.x + 80.0, from.y + 40.0),
        PointerEventButton::Left,
    );
    let ev = events.borrow();
    assert_eq!(ev.first().map(String::as_str), Some("press 0 3"), "{ev:?}");
    let moves = ev.iter().filter(|e| *e == "move").count();
    assert!(
        moves >= 3,
        "the handle kept the drag while the box changed: {ev:?}"
    );
}

#[test]
fn the_font_picker_filters_picks_closes_and_keeps_the_app_usable() {
    let w = window();
    let s = w.global::<EditorState>();
    s.set_text_selected_count(1);
    s.set_text_font("Inter Variable".into());
    let all: Vec<SharedString> = ["Arial", "Caveat", "Inter Variable", "Montserrat"]
        .iter()
        .map(|f| (*f).into())
        .collect();
    let searches = Rc::new(RefCell::new(Vec::<String>::new()));
    let (sr, all_c, ww) = (Rc::clone(&searches), all, w.as_weak());
    s.on_text_font_search(move |q| {
        let st = ww.upgrade().unwrap();
        let st = st.global::<EditorState>();
        sr.borrow_mut().push(q.to_string());
        let q = q.to_lowercase();
        let rows: Vec<SharedString> = all_c
            .iter()
            .filter(|f| f.to_lowercase().contains(&q))
            .cloned()
            .collect();
        st.set_font_matches(ModelRc::new(VecModel::from(rows)));
    });
    let picked = Rc::new(RefCell::new(Vec::<String>::new()));
    let (p, ww) = (Rc::clone(&picked), w.as_weak());
    s.on_text_font_changed(move |name| {
        p.borrow_mut().push(name.to_string());
        ww.upgrade()
            .unwrap()
            .global::<EditorState>()
            .set_text_font(name);
    });
    let picker = only(
        ElementHandle::find_by_accessible_label(&w, "Font").filter(|e| {
            e.accessible_role() == Some(i_slint_backend_testing::AccessibleRole::Combobox)
        }),
        "font picker",
    );
    assert_eq!(picker.accessible_expanded(), Some(false));
    picker.mock_single_click(PointerEventButton::Left);
    assert_eq!(
        picker.accessible_expanded(),
        Some(true),
        "a click opens the list"
    );
    type_text(&w, "mon");
    assert_eq!(
        searches.borrow().last().map(String::as_str),
        Some("mon"),
        "typing reaches the field"
    );
    press_key(&w, Key::Return);
    assert_eq!(picked.borrow().as_slice(), ["Montserrat"]);
    assert_eq!(
        picker.accessible_expanded(),
        Some(false),
        "picking closes the list"
    );
    // Nothing reopens by itself, and the field still takes typing.
    press_key(&w, Key::Escape);
    assert_eq!(picker.accessible_expanded(), Some(false));
    // A click opens the list again with the text selected; typing replaces it.
    picker.mock_single_click(PointerEventButton::Left);
    assert_eq!(picker.accessible_expanded(), Some(true));
    type_text(&w, "cav");
    assert_eq!(searches.borrow().last().map(String::as_str), Some("cav"));
    assert_eq!(picker.accessible_expanded(), Some(true));
    // Conditional and repeated elements exist once laid out.
    let _ = picker.size();
    for f in ElementHandle::find_by_element_type_name(&w, "Flickable") {
        let _ = f.size();
    }
    let row = only(
        ElementHandle::find_by_accessible_label(&w, "Caveat"),
        "Caveat row",
    );
    row.mock_single_click(PointerEventButton::Left);
    assert_eq!(picked.borrow().last().map(String::as_str), Some("Caveat"));
    assert_eq!(
        picker.accessible_expanded(),
        Some(false),
        "a click on a row picks and closes"
    );
    // The rest of the app still responds: Escape clears, a clip click arrives.
    many_clips(&s);
    let clicked = Rc::new(RefCell::new(0));
    let c = Rc::clone(&clicked);
    s.on_clip_pressed(move |_, _, _| *c.borrow_mut() += 1);
    only(
        ElementHandle::find_by_accessible_label(&w, "Clip 0, 5.0 s"),
        "clip",
    )
    .mock_single_click(PointerEventButton::Left);
    assert_eq!(*clicked.borrow(), 1, "clicks reach the timeline again");
}

fn export_window() -> ExportWindow {
    i_slint_backend_testing::init_no_event_loop();
    let w = ExportWindow::new().unwrap();
    slint::select_bundled_translation("en").unwrap();
    w.window().set_size(slint::LogicalSize::new(520.0, 760.0));
    w.show().unwrap();
    w
}

#[test]
fn the_export_window_discloses_advanced_and_gates_hdr() {
    let w = export_window();
    let s = w.global::<ExportState>();
    let refreshes = Rc::new(RefCell::new(0));
    let r = refreshes.clone();
    s.on_export_refresh(move || *r.borrow_mut() += 1);
    let fits = Rc::new(RefCell::new(0));
    let f = fits.clone();
    s.on_layout_changed(move || *f.borrow_mut() += 1);
    s.set_export_hdr_availability(1);

    // Collapsed: no codec picker yet.
    assert!(
        ElementHandle::find_by_accessible_label(&w, "Codec")
            .next()
            .is_none()
    );
    let advanced = only(
        ElementHandle::find_by_accessible_label(&w, "Advanced"),
        "Advanced disclosure",
    );
    advanced.mock_single_click(PointerEventButton::Left);
    assert!(s.get_export_advanced_open());
    assert_eq!(*fits.borrow(), 1, "the window refits to the content");
    only(
        ElementHandle::find_by_accessible_label(&w, "Codec"),
        "codec picker",
    );

    // No HDR sources: clicking the switch does nothing.
    let hdr = only(
        ElementHandle::find_by_accessible_label(&w, "HDR (for iPhone and YouTube HDR)"),
        "HDR switch",
    );
    hdr.mock_single_click(PointerEventButton::Left);
    assert!(!s.get_export_hdr());
    s.set_export_hdr_availability(0);
    hdr.mock_single_click(PointerEventButton::Left);
    assert!(s.get_export_hdr());
    assert!(
        *refreshes.borrow() >= 1,
        "changing an option refreshes the summary"
    );
}

#[test]
fn closing_the_export_window_never_cancels_and_enter_after_success_closes() {
    let w = export_window();
    let s = w.global::<ExportState>();
    let closes = Rc::new(RefCell::new(0));
    let c = closes.clone();
    s.on_close(move || *c.borrow_mut() += 1);
    let cancelled = Rc::new(RefCell::new(false));
    let cc = cancelled.clone();
    s.on_export_cancel(move || *cc.borrow_mut() = true);
    let started = Rc::new(RefCell::new(false));
    let st = started.clone();
    s.on_export_start(move || *st.borrow_mut() = true);

    // Running: Esc closes the window, the export keeps going.
    s.set_export_status(1);
    press_key(&w, Key::Escape);
    assert_eq!(*closes.borrow(), 1);
    assert!(!*cancelled.borrow());

    // Right after success, Enter closes instead of exporting again.
    s.set_export_status(2);
    press_key(&w, Key::Return);
    assert_eq!(*closes.borrow(), 2);
    assert!(!*started.borrow(), "no second export");
}

fn blurry_rows() -> slint::ModelRc<ui::BlurryRow> {
    slint::ModelRc::new(slint::VecModel::from(vec![
        ui::BlurryRow {
            name: "IMG_0412".into(),
            level: 2,
            score: 18,
        },
        ui::BlurryRow {
            name: "IMG_0413".into(),
            level: 1,
            score: 41,
        },
    ]))
}

#[test]
fn the_blurry_question_exports_anyway_cancels_with_esc_and_names_its_rows() {
    let w = export_window();
    let s = w.global::<ExportState>();
    s.set_blurry_rows(blurry_rows());
    s.set_blurry_open(true);
    let anyway = Rc::new(RefCell::new(0));
    let a = anyway.clone();
    s.on_blurry_export_anyway(move || *a.borrow_mut() += 1);
    let cancels = Rc::new(RefCell::new(0));
    let c = cancels.clone();
    s.on_blurry_cancel(move || *c.borrow_mut() += 1);
    let closes = Rc::new(RefCell::new(0));
    let cl = closes.clone();
    s.on_close(move || *cl.borrow_mut() += 1);

    // The rows are buttons that say what they do.
    let labels: Vec<String> =
        ElementHandle::find_by_accessible_label(&w, "Show IMG_0412 on the timeline")
            .map(|e| e.accessible_label().unwrap_or_default().to_string())
            .collect();
    assert_eq!(labels.len(), 1);

    // Esc is Cancel and does not close the export window.
    press_key(&w, Key::Escape);
    assert_eq!(*cancels.borrow(), 1);
    assert_eq!(*closes.borrow(), 0);
    // Return takes the default, "Export anyway".
    press_key(&w, Key::Return);
    assert_eq!(*anyway.borrow(), 1);
}

#[test]
fn clicking_a_blurry_row_reports_its_index() {
    let w = export_window();
    let s = w.global::<ExportState>();
    s.set_blurry_rows(blurry_rows());
    s.set_blurry_open(true);
    let shown = Rc::new(RefCell::new(Vec::new()));
    let sh = shown.clone();
    s.on_blurry_show(move |i| sh.borrow_mut().push(i));
    let row = only(
        ElementHandle::find_by_accessible_label(&w, "Show IMG_0413 on the timeline"),
        "second row",
    );
    row.mock_single_click(PointerEventButton::Left);
    assert_eq!(*shown.borrow(), vec![1]);
}

#[test]
fn the_toolbar_status_button_brings_the_export_window_back() {
    let w = window();
    let s = w.global::<EditorState>();
    let opened = Rc::new(RefCell::new(0));
    let o = opened.clone();
    s.on_open_export(move || *o.borrow_mut() += 1);
    s.set_export_status(1);
    s.set_export_progress(0.42);
    only(
        ElementHandle::find_by_accessible_label(&w, "Exporting… 42%"),
        "status button",
    )
    .mock_single_click(PointerEventButton::Left);
    assert_eq!(*opened.borrow(), 1);
}

/// Holds a modifier while typing `key`.
fn press_with(w: &impl ComponentHandle, modifier: Key, key: &str) {
    let m: SharedString = modifier.into();
    w.window()
        .dispatch_event(WindowEvent::KeyPressed { text: m.clone() });
    w.window()
        .dispatch_event(WindowEvent::KeyPressed { text: key.into() });
    w.window()
        .dispatch_event(WindowEvent::KeyReleased { text: key.into() });
    w.window()
        .dispatch_event(WindowEvent::KeyReleased { text: m });
}

#[test]
fn app_wide_shortcuts_work_from_anywhere_and_not_while_typing() {
    let w = window();
    let e = w.global::<EditorState>();
    let saves = Rc::new(RefCell::new(Vec::new()));
    let s = saves.clone();
    e.on_save_project(move || s.borrow_mut().push("save"));
    let s = saves.clone();
    e.on_save_project_as(move || s.borrow_mut().push("save as"));
    let dups = Rc::new(RefCell::new(0));
    let d = dups.clone();
    e.on_duplicate_selected(move || *d.borrow_mut() += 1);

    // Focus in the library search field: Ctrl+S still saves, plain typing
    // goes into the field.
    let search = only(
        ElementHandle::find_by_accessible_label(&w, "Search the library"),
        "search field",
    );
    search.mock_single_click(PointerEventButton::Left);
    type_text(&w, "s");
    assert!(saves.borrow().is_empty(), "typing an s does not save");
    press_with(&w, Key::Control, "s");
    assert_eq!(*saves.borrow(), ["save"]);
    press_with(&w, Key::Control, "S");
    assert_eq!(saves.borrow().len(), 2);

    // Menu shortcuts work wherever the focus is, but only when their item
    // is enabled: Duplicate needs a selected clip.
    press_with(&w, Key::Control, "d");
    assert_eq!(*dups.borrow(), 0, "nothing selected: Duplicate is disabled");
    e.set_selected_count(1);
    press_with(&w, Key::Control, "d");
    assert_eq!(*dups.borrow(), 1, "from the library's search field too");
}

fn right_click(w: &MainWindow, at: LogicalPosition) {
    w.window()
        .dispatch_event(WindowEvent::PointerMoved { position: at });
    w.window().dispatch_event(WindowEvent::PointerPressed {
        position: at,
        button: PointerEventButton::Right,
    });
    w.window().dispatch_event(WindowEvent::PointerReleased {
        position: at,
        button: PointerEventButton::Right,
    });
}

fn drag_along(w: &MainWindow, from: LogicalPosition, dxs: &[f32]) {
    w.window()
        .dispatch_event(WindowEvent::PointerMoved { position: from });
    w.window().dispatch_event(WindowEvent::PointerPressed {
        position: from,
        button: PointerEventButton::Left,
    });
    for dx in dxs {
        w.window().dispatch_event(WindowEvent::PointerMoved {
            position: LogicalPosition::new(from.x + dx, from.y),
        });
    }
    w.window().dispatch_event(WindowEvent::PointerReleased {
        position: LogicalPosition::new(from.x + dxs.last().copied().unwrap_or(0.0), from.y),
        button: PointerEventButton::Left,
    });
}

#[test]
fn right_clicks_on_the_strip_ask_for_the_clip_menu() {
    let w = window();
    let s = w.global::<EditorState>();
    many_clips(&s);
    let asked = Rc::new(RefCell::new(Vec::new()));
    let a = Rc::clone(&asked);
    s.on_clip_context_at(move |i, _, _| a.borrow_mut().push(i));
    let clip = only(
        ElementHandle::find_by_accessible_label(&w, "Clip 1, 5.0 s"),
        "clip",
    );
    right_click(&w, centre(&clip));
    assert_eq!(*asked.borrow(), [1], "a right-click on a clip names it");
}

#[test]
fn right_clicks_on_the_text_lane_name_the_text_or_the_lane() {
    let w = window();
    let s = w.global::<EditorState>();
    many_clips(&s);
    s.set_text_rows(2);
    s.set_text_blocks(ModelRc::new(VecModel::from(vec![TextBlockView {
        index: 0,
        x: 300.0,
        width: 300.0,
        row: 1,
        title: "Summer".into(),
        selected: false,
        focused: false,
        drop_target: false,
    }])));
    let asked = Rc::new(RefCell::new(Vec::new()));
    let a = Rc::clone(&asked);
    s.on_text_lane_context(move |i, _, lane| a.borrow_mut().push((i, lane)));
    let block = only(
        ElementHandle::find_by_accessible_label(&w, "Summer"),
        "text block",
    );
    let at = centre(&block);
    right_click(&w, at);
    // The open menu takes the next click; close it first.
    press_key(&w, Key::Escape);
    // Empty space in the lane above the block.
    right_click(
        &w,
        LogicalPosition::new(at.x - 250.0, at.y - block.size().height),
    );
    assert_eq!(*asked.borrow(), [(0, 1), (-1, 0)]);
}

#[test]
fn photo_edges_trim_and_the_transition_line_drags() {
    let w = window();
    let s = w.global::<EditorState>();
    many_clips(&s);
    let clips = s.get_clips();
    let mut c = clips.row_data(1).unwrap();
    c.transition = 1;
    c.overlap = 40.0;
    clips.set_row_data(1, c);
    let events = Rc::new(RefCell::new(Vec::new()));
    let e = Rc::clone(&events);
    s.on_trim_dragged(move |i, left, _| e.borrow_mut().push(format!("trim {i} {left}")));
    let e = Rc::clone(&events);
    s.on_transition_dragged(move |i, _| e.borrow_mut().push(format!("line {i}")));
    let e = Rc::clone(&events);
    s.on_transition_released(move |i, _| e.borrow_mut().push(format!("line up {i}")));
    let clip = only(
        ElementHandle::find_by_accessible_label(&w, "Clip 1, 5.0 s"),
        "clip",
    );
    let p = clip.absolute_position();
    let mid_y = p.y + 20.0;
    // Right edge of a photo (not a video) trims.
    drag_along(
        &w,
        LogicalPosition::new(p.x + clip.size().width - 4.0, mid_y),
        &[-10.0, -20.0],
    );
    // The transition line ends 40 px into the clip.
    drag_along(&w, LogicalPosition::new(p.x + 38.0, mid_y), &[10.0, 20.0]);
    let ev = events.borrow();
    assert!(ev.contains(&"trim 1 false".to_owned()), "{ev:?}");
    assert!(ev.contains(&"line 1".to_owned()), "{ev:?}");
    assert!(ev.contains(&"line up 1".to_owned()), "{ev:?}");
}

#[test]
fn a_clip_drag_reorders_only_with_alt() {
    let w = window();
    let s = w.global::<EditorState>();
    many_clips(&s);
    let flags = Rc::new(RefCell::new(Vec::new()));
    let f = Rc::clone(&flags);
    s.on_clip_released(move |_, reorder| f.borrow_mut().push(reorder));
    let clip = only(
        ElementHandle::find_by_accessible_label(&w, "Clip 1, 5.0 s"),
        "clip",
    );
    let from = centre(&clip);
    drag_along(&w, from, &[40.0, 80.0]);
    let alt: SharedString = Key::Alt.into();
    w.window()
        .dispatch_event(WindowEvent::KeyPressed { text: alt.clone() });
    drag_along(&w, from, &[40.0, 80.0]);
    w.window()
        .dispatch_event(WindowEvent::KeyReleased { text: alt });
    assert_eq!(*flags.borrow(), [false, true]);
}

#[test]
fn a_folder_opens_on_double_click_and_items_ask_for_their_menu() {
    let w = window();
    let l = w.global::<ui::LibraryState>();
    let cells = vec![ui::MediaCell {
        index: 0,
        id: "m".into(),
        title: "IMG_0001.jpg".into(),
        ..Default::default()
    }];
    let rows = vec![
        ui::GridRow {
            cells: ModelRc::default(),
            folders: ModelRc::new(VecModel::from(vec![ui::FolderCell {
                id: 7,
                name: "Italy".into(),
                count: 3,
            }])),
        },
        ui::GridRow {
            cells: ModelRc::new(VecModel::from(cells)),
            folders: ModelRc::default(),
        },
    ];
    l.set_rows(ModelRc::new(VecModel::from(rows)));
    l.set_total_count(1);
    let events = Rc::new(RefCell::new(Vec::new()));
    let e = Rc::clone(&events);
    l.on_open_folder(move |id| e.borrow_mut().push(format!("open {id}")));
    let e = Rc::clone(&events);
    l.on_cell_context(move |i| e.borrow_mut().push(format!("menu {i}")));
    let folder = only(
        ElementHandle::find_by_accessible_label(&w, "Folder Italy"),
        "folder",
    );
    // The default action (Enter, screen readers) opens it like a double-click.
    folder.invoke_accessible_default_action();
    let item = only(
        ElementHandle::find_by_accessible_label(&w, "IMG_0001.jpg"),
        "item",
    );
    right_click(&w, centre(&item));
    assert_eq!(*events.borrow(), ["open 7", "menu 0"]);
}

#[test]
fn a_project_card_opens_and_esc_closes_the_browser() {
    i_slint_backend_testing::init_no_event_loop();
    let w = ui::ProjectsWindow::new().unwrap();
    slint::select_bundled_translation("en").unwrap();
    w.set_cards(ModelRc::new(VecModel::from(vec![
        ui::ProjectCard {
            title: "Italy".into(),
            clips: 3,
            ..Default::default()
        },
        ui::ProjectCard {
            title: "Alps".into(),
            ..Default::default()
        },
    ])));
    w.show().unwrap();
    let events = Rc::new(RefCell::new(Vec::new()));
    let e = Rc::clone(&events);
    w.on_open(move |i| e.borrow_mut().push(format!("open {i}")));
    let e = Rc::clone(&events);
    w.on_close_window(move || e.borrow_mut().push("close".to_owned()));
    let alps = only(ElementHandle::find_by_accessible_label(&w, "Alps"), "card");
    alps.invoke_accessible_default_action();
    press_key(&w, Key::Escape);
    assert_eq!(*events.borrow(), ["open 1", "close"]);
}

#[test]
fn the_about_window_offers_licences_and_closes_on_esc() {
    i_slint_backend_testing::init_no_event_loop();
    let w = ui::AboutWindow::new().unwrap();
    slint::select_bundled_translation("en").unwrap();
    w.set_app_version("1.2.3".into());
    w.set_licences_available(true);
    w.show().unwrap();
    let events = Rc::new(RefCell::new(Vec::new()));
    let e = Rc::clone(&events);
    w.on_open_licences(move || e.borrow_mut().push("licences"));
    let e = Rc::clone(&events);
    w.on_close_window(move || e.borrow_mut().push("close"));
    only(
        ElementHandle::find_by_accessible_label(&w, "Third-party licences"),
        "licences button",
    )
    .invoke_accessible_default_action();
    press_key(&w, Key::Escape);
    assert_eq!(*events.borrow(), ["licences", "close"]);
}

#[test]
fn the_timeline_bar_acts_on_the_selection_only_when_there_is_one() {
    let w = window();
    let s = w.global::<EditorState>();
    many_clips(&s);
    let events = Rc::new(RefCell::new(Vec::new()));
    let e = Rc::clone(&events);
    s.on_remove_gaps(move || e.borrow_mut().push("gaps"));
    let e = Rc::clone(&events);
    s.on_add_closing_card(move || e.borrow_mut().push("closing"));
    let label = |text: &str| only(ElementHandle::find_by_accessible_label(&w, text), text);
    assert_eq!(
        label("Remove from timeline (Delete)").accessible_enabled(),
        Some(false)
    );
    assert_eq!(
        label("Remove gaps between the selected clips").accessible_enabled(),
        Some(false)
    );
    s.set_selected_count(2);
    s.set_can_remove_gaps(true);
    assert_eq!(
        label("Remove 2 from timeline (Delete)").accessible_enabled(),
        Some(true)
    );
    let gaps = label("Remove gaps between the selected clips");
    assert_eq!(gaps.accessible_enabled(), Some(true));
    gaps.invoke_accessible_default_action();
    label("Add closing card").invoke_accessible_default_action();
    assert_eq!(*events.borrow(), ["gaps", "closing"]);
}

/// Three collage cells in the inspector (as `editor_ui::collage` sends them).
fn collage_inspector(s: &EditorState) {
    use ui::CollageCellView;
    let cell = |x: f32, y: f32, w: f32, h: f32, title: &str| CollageCellView {
        x,
        y,
        width: w,
        height: h,
        title: title.into(),
        ..Default::default()
    };
    s.set_selected_count(1);
    s.set_clip_count(1);
    s.set_has_collage_target(true);
    s.set_collage_cells(ModelRc::new(VecModel::from(vec![
        cell(0.0, 0.0, 0.5, 1.0, "a.jpg"),
        cell(0.5, 0.0, 0.5, 0.5, "b.jpg"),
        cell(0.5, 0.5, 0.5, 0.5, "c.mov"),
    ])));
}

#[test]
fn collage_cells_swap_on_two_clicks_and_on_a_drag() {
    let w = window();
    let s = w.global::<EditorState>();
    collage_inspector(&s);
    let swaps = Rc::new(RefCell::new(Vec::new()));
    let sw = Rc::clone(&swaps);
    s.on_collage_swap(move |a, b| sw.borrow_mut().push((a, b)));
    let drops = Rc::new(RefCell::new(Vec::new()));
    let dr = Rc::clone(&drops);
    s.on_collage_drop(move |from, x, y| dr.borrow_mut().push((from, x, y)));
    let first = only(
        ElementHandle::find_by_accessible_label(&w, "Picture 1: a.jpg"),
        "cell 1",
    );
    let second = only(
        ElementHandle::find_by_accessible_label(&w, "Picture 2: b.jpg"),
        "cell 2",
    );
    let third = only(
        ElementHandle::find_by_accessible_label(&w, "Picture 3: c.mov"),
        "cell 3",
    );
    first.mock_single_click(PointerEventButton::Left);
    assert_eq!(s.get_collage_picked(), 0, "the first click picks the cell");
    second.mock_single_click(PointerEventButton::Left);
    assert_eq!(*swaps.borrow(), vec![(0, 1)]);
    assert_eq!(s.get_collage_picked(), -1, "put down after the swap");
    // Clicking a picked cell again puts it down without a swap.
    first.mock_single_click(PointerEventButton::Left);
    first.mock_single_click(PointerEventButton::Left);
    assert_eq!(s.get_collage_picked(), -1);
    assert_eq!(swaps.borrow().len(), 1);
    // Drag the first cell onto the third: the drop lands inside it.
    first.mock_drag(centre(&third), PointerEventButton::Left);
    let d = drops.borrow();
    assert_eq!(d.len(), 1, "{d:?}");
    let (from, x, y) = d[0];
    assert_eq!(from, 0);
    assert!(x > 0.5 && y > 0.5, "released over the third cell: {x} {y}");
    assert_eq!(swaps.borrow().len(), 1, "a drag is not also a click");
    drop(d);
    // Every cell has a remove button; it reports its cell.
    let removed = Rc::new(RefCell::new(Vec::new()));
    let rm = Rc::clone(&removed);
    s.on_collage_remove(move |i| rm.borrow_mut().push(i));
    only(
        ElementHandle::find_by_accessible_label(&w, "Remove picture 2 from the collage"),
        "remove button",
    )
    .mock_single_click(PointerEventButton::Left);
    assert_eq!(*removed.borrow(), vec![1]);
    assert_eq!(swaps.borrow().len(), 1, "removing is not a pick");
    // The canvas published where it is, for drops from the library.
    let r = s.get_collage_drop_rect();
    assert!(r.width > 100.0 && r.height > 50.0, "{r:?}");
    // Escape during a drag puts the picture back: no drop, no pick.
    let from = centre(&first);
    w.window()
        .dispatch_event(WindowEvent::PointerMoved { position: from });
    w.window().dispatch_event(WindowEvent::PointerPressed {
        position: from,
        button: PointerEventButton::Left,
    });
    let to = centre(&third);
    w.window()
        .dispatch_event(WindowEvent::PointerMoved { position: to });
    press_key(&w, Key::Escape);
    w.window().dispatch_event(WindowEvent::PointerReleased {
        position: to,
        button: PointerEventButton::Left,
    });
    assert_eq!(drops.borrow().len(), 1, "cancelled");
    assert_eq!(s.get_collage_picked(), -1);
}

type PointerLog = Rc<RefCell<Vec<(i32, f32, f32, bool, bool)>>>;

/// The crop window with its canvas; the rectangle fills 0.2..0.6 x 0.25..0.75
/// of a 3:2 photo. Returns the window, the pointer log and a mapper from
/// photo fractions to window positions.
fn crop_window() -> (
    ui::CropAreaWindow,
    PointerLog,
    impl Fn(f32, f32) -> LogicalPosition,
) {
    i_slint_backend_testing::init_no_event_loop();
    let w = ui::CropAreaWindow::new().unwrap();
    slint::select_bundled_translation("en").unwrap();
    w.window().set_size(slint::LogicalSize::new(760.0, 680.0));
    w.show().unwrap();
    w.set_aspect(1.5);
    w.set_crop_x(0.2);
    w.set_crop_y(0.25);
    w.set_crop_w(0.4);
    w.set_crop_h(0.5);
    let events: PointerLog = Rc::new(RefCell::new(Vec::new()));
    let e = Rc::clone(&events);
    w.on_crop_pointer(move |kind, x, y, shift, alt| e.borrow_mut().push((kind, x, y, shift, alt)));
    let canvas = ElementHandle::find_by_accessible_label(&w, "Crop area")
        .find(|e| e.accessible_role() == Some(i_slint_backend_testing::AccessibleRole::Groupbox))
        .expect("crop canvas");
    let p = canvas.absolute_position();
    let size = canvas.size();
    let pic_w = size.width.min(size.height * 1.5);
    let pic_h = pic_w / 1.5;
    let (px, py) = (
        p.x + (size.width - pic_w) / 2.0,
        p.y + (size.height - pic_h) / 2.0,
    );
    (w, events, move |fx, fy| {
        LogicalPosition::new(px + fx * pic_w, py + fy * pic_h)
    })
}

#[test]
fn the_crop_canvas_reports_presses_drags_and_modifiers_as_fractions() {
    let (w, events, at) = crop_window();
    w.window().dispatch_event(WindowEvent::PointerMoved {
        position: at(0.4, 0.5),
    });
    w.window().dispatch_event(WindowEvent::PointerPressed {
        position: at(0.4, 0.5),
        button: PointerEventButton::Left,
    });
    w.window().dispatch_event(WindowEvent::PointerMoved {
        position: at(0.5, 0.55),
    });
    w.window().dispatch_event(WindowEvent::PointerReleased {
        position: at(0.5, 0.55),
        button: PointerEventButton::Left,
    });
    let ev = events.borrow();
    let down = ev.iter().find(|e| e.0 == 0).expect("down");
    assert!(
        (down.1 - 0.4).abs() < 0.02 && (down.2 - 0.5).abs() < 0.02,
        "{down:?}"
    );
    let moved = ev
        .iter()
        .rev()
        .find(|e| e.0 == 1)
        .expect("move while pressed");
    assert!(
        (moved.1 - 0.5).abs() < 0.02 && (moved.2 - 0.55).abs() < 0.02,
        "{moved:?}"
    );
    assert!(ev.iter().any(|e| e.0 == 2), "up");
}

#[test]
fn a_corner_handle_press_lands_on_the_corner_and_hover_is_reported() {
    let (w, events, at) = crop_window();
    // The south-east handle sits at (0.6, 0.75).
    w.window().dispatch_event(WindowEvent::PointerMoved {
        position: at(0.6, 0.75),
    });
    w.window().dispatch_event(WindowEvent::PointerPressed {
        position: at(0.6, 0.75),
        button: PointerEventButton::Left,
    });
    for dx in [0.02, 0.05, 0.1] {
        w.window().dispatch_event(WindowEvent::PointerMoved {
            position: at(0.6 + dx, 0.75 + dx),
        });
    }
    w.window().dispatch_event(WindowEvent::PointerReleased {
        position: at(0.7, 0.85),
        button: PointerEventButton::Left,
    });
    let ev = events.borrow();
    assert!(
        ev.iter().any(|e| e.0 == 3),
        "hover before the press: {ev:?}"
    );
    let down = ev.iter().find(|e| e.0 == 0).expect("down");
    assert!(
        (down.1 - 0.6).abs() < 0.02 && (down.2 - 0.75).abs() < 0.02,
        "{down:?}"
    );
    let last = ev.iter().rev().find(|e| e.0 == 1).expect("drag");
    assert!(last.1 > 0.68 && last.2 > 0.83, "{last:?}");
}

#[test]
fn the_crop_window_arrows_nudge_the_buttons_and_keys_work() {
    let (w, _events, _at) = crop_window();
    let nudges = Rc::new(RefCell::new(Vec::new()));
    let n = Rc::clone(&nudges);
    w.on_crop_nudge(move |dx, dy, shift| n.borrow_mut().push((dx, dy, shift)));
    press_key(&w, Key::LeftArrow);
    press_key(&w, Key::DownArrow);
    assert_eq!(*nudges.borrow(), vec![(-1, 0, false), (0, 1, false)]);
    let shapes = Rc::new(RefCell::new(Vec::new()));
    let sh = Rc::clone(&shapes);
    w.on_shape_chosen(move |frame| sh.borrow_mut().push(frame));
    let free = ElementHandle::find_by_accessible_label(&w, "Free")
        .next()
        .expect("Free segment");
    free.invoke_accessible_default_action();
    let frame = ElementHandle::find_by_accessible_label(&w, "Frame shape (16:9)")
        .next()
        .expect("Frame shape segment");
    frame.invoke_accessible_default_action();
    assert_eq!(*shapes.borrow(), vec![false, true]);
    let whole = Rc::new(RefCell::new(0));
    let wh = Rc::clone(&whole);
    w.on_whole_photo(move || *wh.borrow_mut() += 1);
    ElementHandle::find_by_accessible_label(&w, "Whole photo")
        .next()
        .expect("Whole photo")
        .invoke_accessible_default_action();
    assert_eq!(*whole.borrow(), 1);
    let saved = Rc::new(RefCell::new(0));
    let sv = Rc::clone(&saved);
    w.on_save(move || *sv.borrow_mut() += 1);
    press_key(&w, Key::Return);
    assert_eq!(*saved.borrow(), 1);
    let cancelled = Rc::new(RefCell::new(0));
    let c = Rc::clone(&cancelled);
    w.on_cancel(move || *c.borrow_mut() += 1);
    press_key(&w, Key::Escape);
    assert_eq!(*cancelled.borrow(), 1);
}

#[test]
fn inspector_sections_open_and_close_and_keep_their_state() {
    let w = window();
    let s = w.global::<EditorState>();
    many_clips(&s);
    s.set_selected_count(1);
    let sections = w.global::<ui::InspectorSections>();
    assert!(sections.get_transition(), "open by default");
    assert!(!sections.get_motion(), "rarely used: closed");
    let header = only(
        ElementHandle::find_by_accessible_label(&w, "Transition into clip").filter(|e| {
            e.accessible_role() == Some(i_slint_backend_testing::AccessibleRole::Button)
        }),
        "transition header",
    );
    assert_eq!(header.accessible_expanded(), Some(true));
    let motion = || {
        only(
            ElementHandle::find_by_accessible_label(&w, "Motion").filter(|e| {
                e.accessible_role() == Some(i_slint_backend_testing::AccessibleRole::Button)
            }),
            "motion header",
        )
        .absolute_position()
        .y
    };
    let below = motion();
    header.mock_single_click(PointerEventButton::Left);
    assert!(!sections.get_transition(), "a click closes it");
    assert_eq!(header.accessible_expanded(), Some(false));
    // The section closes with a short slide: part way after 100 ms, done
    // after the panel duration; then its controls take no room.
    i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(100));
    let mid = motion();
    assert!(mid < below - 5.0, "moving: {below} -> {mid}");
    i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(300));
    let end = motion();
    assert!(end < mid - 5.0, "still moving after 100 ms: {mid} -> {end}");
    i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(300));
    assert!((motion() - end).abs() < 0.5, "settled");
    // Rebuilding the inspector (another selection) keeps the state.
    s.set_selected_count(2);
    s.set_selected_count(1);
    assert!(!sections.get_transition());
    // Enter on the focused header opens it again.
    header.mock_single_click(PointerEventButton::Left);
    assert!(sections.get_transition());
}

#[test]
fn the_menu_key_opens_context_menus_on_the_strip_and_in_the_library() {
    let w = window();
    let s = w.global::<EditorState>();
    many_clips(&s);
    let strip_menus = Rc::new(RefCell::new(0));
    let c = Rc::clone(&strip_menus);
    s.on_strip_menu_key(move || *c.borrow_mut() += 1);
    only(
        ElementHandle::find_by_accessible_label(&w, "Clip 0, 5.0 s"),
        "clip",
    )
    .mock_single_click(PointerEventButton::Left);
    press_key(&w, Key::Menu);
    assert_eq!(*strip_menus.borrow(), 1, "Menu key on the strip");
    press_key(&w, Key::Escape); // closes the menu
    press_with(&w, Key::Shift, &SharedString::from(Key::F10));
    assert_eq!(*strip_menus.borrow(), 2, "Shift+F10 on the strip");

    let l = w.global::<ui::LibraryState>();
    let grid_menus = Rc::new(RefCell::new(0));
    let g = Rc::clone(&grid_menus);
    l.on_grid_menu_key(move || *g.borrow_mut() += 1);
    let grid = only(
        ElementHandle::find_by_accessible_label(&w, "Library items"),
        "library grid",
    );
    press_key(&w, Key::Escape);
    grid.mock_single_click(PointerEventButton::Left);
    press_key(&w, Key::Menu);
    assert_eq!(*grid_menus.borrow(), 1, "Menu key in the library");
}

#[test]
fn the_text_lane_uses_the_same_keys_as_the_clips() {
    let w = window();
    let s = w.global::<EditorState>();
    many_clips(&s);
    s.set_text_blocks(ModelRc::new(VecModel::from(vec![TextBlockView {
        index: 0,
        x: 300.0,
        width: 300.0,
        row: 0,
        title: "Summer".into(),
        selected: true,
        focused: false,
        drop_target: false,
    }])));
    s.set_text_selected_count(1);
    let log = Rc::new(RefCell::new(Vec::<String>::new()));
    let l = Rc::clone(&log);
    s.on_text_lane_navigate(move |fwd, mode| l.borrow_mut().push(format!("nav {fwd} {mode}")));
    let l = Rc::clone(&log);
    s.on_text_lane_shift_time(move |f| l.borrow_mut().push(format!("time {f}")));
    let l = Rc::clone(&log);
    s.on_text_nudge(move |_, _, _| l.borrow_mut().push("nudge".into()));
    let l = Rc::clone(&log);
    s.on_step_frames(move |n| l.borrow_mut().push(format!("frames {n}")));
    let block = only(
        ElementHandle::find_by_accessible_label(&w, "Summer"),
        "text block",
    );
    block.mock_single_click(PointerEventButton::Left);
    log.borrow_mut().clear();
    press_key(&w, Key::DownArrow);
    press_with(&w, Key::Alt, &SharedString::from(Key::RightArrow));
    press_key(&w, Key::RightArrow);
    let got = log.borrow().clone();
    assert_eq!(
        got,
        ["nav true 0", "time 1", "frames 1"],
        "no in-frame nudge from the lane"
    );
    // With the preview focused, arrows nudge the text in the frame.
    s.set_preview_focused(true);
    log.borrow_mut().clear();
    press_key(&w, Key::RightArrow);
    assert_eq!(*log.borrow(), ["nudge"]);
}

#[test]
fn clips_cut_copy_and_paste_on_the_timeline_but_text_fields_keep_the_keys() {
    let w = window();
    let s = w.global::<EditorState>();
    many_clips(&s);
    let log = Rc::new(RefCell::new(Vec::<&str>::new()));
    let l = Rc::clone(&log);
    s.on_cut_clips(move || l.borrow_mut().push("cut"));
    let l = Rc::clone(&log);
    s.on_copy_clips(move || l.borrow_mut().push("copy"));
    let l = Rc::clone(&log);
    s.on_paste_clips(move || l.borrow_mut().push("paste"));

    only(
        ElementHandle::find_by_accessible_label(&w, "Search the library"),
        "search field",
    )
    .mock_single_click(PointerEventButton::Left);
    press_with(&w, Key::Control, "c");
    press_with(&w, Key::Control, "v");
    assert!(log.borrow().is_empty(), "the search field copies its text");

    only(
        ElementHandle::find_by_accessible_label(&w, "Clip 0, 5.0 s"),
        "clip",
    )
    .mock_single_click(PointerEventButton::Left);
    press_with(&w, Key::Control, "x");
    press_with(&w, Key::Control, "c");
    press_with(&w, Key::Control, "v");
    assert_eq!(*log.borrow(), ["cut", "copy", "paste"]);
}

#[test]
fn a_click_on_empty_strip_space_clears_the_selection_and_a_scrub_does_not() {
    let w = window();
    let s = w.global::<EditorState>();
    many_clips(&s);
    let cleared = Rc::new(RefCell::new(0));
    let c = Rc::clone(&cleared);
    s.on_clear_selection(move || *c.borrow_mut() += 1);
    let clip = only(
        ElementHandle::find_by_accessible_label(&w, "Clip 0, 5.0 s"),
        "clip",
    );
    let p = centre(&clip);
    // The 4 px gap between clip 0 and clip 1.
    let gap = LogicalPosition::new(p.x + 100.0, p.y);
    drag_along(&w, gap, &[0.0]);
    assert_eq!(*cleared.borrow(), 1, "a click clears");
    drag_along(&w, gap, &[20.0, 60.0]);
    assert_eq!(*cleared.borrow(), 1, "scrubbing keeps the selection");
    clip.mock_single_click(PointerEventButton::Left);
    assert_eq!(*cleared.borrow(), 1, "a click on a clip does not clear");
}

#[test]
fn the_snapping_toggle_menu_and_s_key_share_one_state() {
    let w = window();
    let s = w.global::<EditorState>();
    many_clips(&s);
    let calls = Rc::new(RefCell::new(Vec::<bool>::new()));
    let c = Rc::clone(&calls);
    let mirror = w.as_weak();
    s.on_set_snapping(move |on| {
        c.borrow_mut().push(on);
        // Rust stores the state and mirrors it back.
        if let Some(m) = mirror.upgrade() {
            m.global::<EditorState>().set_snapping(on);
        }
    });
    let button = || {
        only(
            ElementHandle::find_by_accessible_label(&w, "Snap texts to photos and videos (S)"),
            "snapping button",
        )
    };
    assert!(s.get_snapping());
    assert_eq!(button().accessible_checked(), Some(true));

    button().invoke_accessible_default_action();
    assert_eq!(*calls.borrow(), [false]);
    assert!(!s.get_snapping());
    assert_eq!(button().accessible_checked(), Some(false));

    // S with the editor focused toggles again.
    only(
        ElementHandle::find_by_accessible_label(&w, "Clip 0, 5.0 s"),
        "clip",
    )
    .mock_single_click(PointerEventButton::Left);
    type_text(&w, "s");
    assert_eq!(*calls.borrow(), [false, true]);
    assert!(s.get_snapping());
    assert_eq!(button().accessible_checked(), Some(true));

    // A text field keeps the letter.
    only(
        ElementHandle::find_by_accessible_label(&w, "Search the library"),
        "search field",
    )
    .mock_single_click(PointerEventButton::Left);
    type_text(&w, "s");
    assert_eq!(calls.borrow().len(), 2, "typing S does not toggle");
}

#[test]
fn a_right_click_on_a_collage_picture_focuses_it_and_asks_for_its_menu() {
    let w = window();
    let s = w.global::<EditorState>();
    collage_inspector(&s);
    let asked = Rc::new(RefCell::new(Vec::new()));
    let a = Rc::clone(&asked);
    s.on_collage_cell_context(move |i| a.borrow_mut().push(i));
    let first = only(
        ElementHandle::find_by_accessible_label(&w, "Picture 1: a.jpg"),
        "cell 1",
    );
    let second = only(
        ElementHandle::find_by_accessible_label(&w, "Picture 2: b.jpg"),
        "cell 2",
    );
    first.mock_single_click(PointerEventButton::Left);
    assert_eq!(s.get_collage_picked(), 0);
    // Shift+F10 on the focused slots asks for the focused cell's menu.
    press_with(&w, Key::Shift, &SharedString::from(Key::F10));
    assert_eq!(*asked.borrow(), vec![0]);
    assert_eq!(s.get_collage_picked(), 0);
    press_key(&w, Key::Escape); // closes the menu
    // Right-click on another cell: its menu is asked for, the pick stays.
    second.mock_single_click(PointerEventButton::Right);
    assert_eq!(*asked.borrow(), vec![0, 1]);
    assert_eq!(
        s.get_collage_picked(),
        0,
        "a right-click does not pick or swap"
    );
}

#[test]
fn a_right_click_on_a_collage_card_reports_the_point() {
    let w = window();
    let s = w.global::<EditorState>();
    let cell = |x: f32| ui::CollageCellView {
        x,
        y: 0.0,
        width: 0.5,
        height: 1.0,
        title: "a.jpg".into(),
        ..Default::default()
    };
    let clip = TimelineClip {
        index: 0,
        id: "c0".into(),
        title: "Collage".into(),
        x: 8.0,
        width: 196.0,
        duration_text: "5.0 s".into(),
        is_collage: true,
        cells: ModelRc::new(VecModel::from(vec![cell(0.0), cell(0.5)])),
        sharpness: -1,
        ..Default::default()
    };
    s.set_clips(ModelRc::new(VecModel::from(vec![clip])));
    s.set_clip_count(1);
    s.set_strip_width(400.0);
    let asked = Rc::new(RefCell::new(Vec::new()));
    let a = Rc::clone(&asked);
    s.on_clip_context_at(move |i, x, y| a.borrow_mut().push((i, x, y)));
    let card = only(
        ElementHandle::find_by_accessible_label(&w, "Collage, 2 pictures, 5.0 s"),
        "collage card",
    );
    let pos = card.absolute_position();
    let size = card.size();
    let at = LogicalPosition::new(pos.x + size.width * 0.75, pos.y + size.height * 0.4);
    right_click(&w, at);
    let asked = asked.borrow();
    assert_eq!(asked.len(), 1, "one request per right-click");
    let (i, x, y) = asked[0];
    assert_eq!(i, 0);
    assert!(
        x > size.width / 2.0,
        "x {x} is in the right half of {}",
        size.width
    );
    assert!(y > 3.0, "y {y} is inside the picture area");
}

/// The "Animation in" / "Animation out" pickers list every text motion,
/// in `TextMotion::ALL` order (the index is the motion).
#[test]
fn text_motion_pickers_list_every_motion_in_order() {
    let w = window();
    let names = w.global::<ui::TextMotions>().get_names();
    assert_eq!(
        names.row_count(),
        clipforge_core::text::TextMotion::ALL.len()
    );
    let name = |i: usize| names.row_data(i).unwrap_or_default();
    assert_eq!(name(0), "None");
    assert_eq!(name(10), "Zoom", "the motions from before keep their index");
    let typewriter = clipforge_core::text::TextMotion::Typewriter.index();
    assert_eq!(name(typewriter), "Typewriter");
    let last = clipforge_core::text::TextMotion::LineByLine.index();
    assert_eq!(name(last), "Line by line");
}

/// Text gallery (#16): the Texts tab opens the gallery; a double-click or
/// Enter asks to add the block, arrows move the selection, the pointer over
/// a tile makes it play, and a drag reports its moves.
#[test]
fn the_texts_tab_shows_the_gallery_and_its_tiles_add_play_and_drag() {
    let w = window();
    let shell = w.global::<ui::Shell>();
    assert_eq!(shell.get_library_tab(), 0);
    let texts_tab = only(
        ElementHandle::find_by_accessible_label(&w, "Texts")
            .filter(|e| e.accessible_role() == Some(i_slint_backend_testing::AccessibleRole::Tab)),
        "Texts tab",
    );
    texts_tab.mock_single_click(PointerEventButton::Left);
    assert_eq!(shell.get_library_tab(), 1, "the tab switches");

    let g = w.global::<ui::TextGalleryState>();
    let tiles: Vec<ui::TextBlockTileData> = (0..3)
        .map(|i| ui::TextBlockTileData {
            index: i,
            ..Default::default()
        })
        .collect();
    g.set_groups(ModelRc::new(VecModel::from(vec![ui::TextBlockGroup {
        category: 0,
        tiles: ModelRc::new(VecModel::from(tiles)),
    }])));
    g.set_count(3);
    let events = Rc::new(RefCell::new(Vec::new()));
    let e = Rc::clone(&events);
    g.on_activate(move |i| e.borrow_mut().push(format!("add {i}")));
    let e = Rc::clone(&events);
    g.on_play(move |i| e.borrow_mut().push(format!("play {i}")));
    let e = Rc::clone(&events);
    g.on_tile_dragged(move |i, _, _| e.borrow_mut().push(format!("drag {i}")));
    let e = Rc::clone(&events);
    g.on_tile_released(move |i, _, _| e.borrow_mut().push(format!("drop {i}")));

    let tile = only(
        ElementHandle::find_by_accessible_label(&w, "Big title"),
        "first tile",
    );
    let at = centre(&tile);
    w.window()
        .dispatch_event(WindowEvent::PointerMoved { position: at });
    assert!(
        events.borrow().contains(&"play 0".to_owned()),
        "{:?}",
        events.borrow()
    );
    tile.mock_single_click(PointerEventButton::Left);
    slint::platform::update_timers_and_animations();
    tile.mock_single_click(PointerEventButton::Left);
    assert_eq!(g.get_selected(), 0);
    assert!(
        events.borrow().contains(&"add 0".to_owned()),
        "double-click adds: {:?}",
        events.borrow()
    );

    press_key(&w, Key::RightArrow);
    assert_eq!(g.get_selected(), 1, "arrows move the selection");
    press_key(&w, Key::Return);
    assert!(events.borrow().contains(&"add 1".to_owned()), "Enter adds");

    events.borrow_mut().clear();
    tile.mock_drag(
        LogicalPosition::new(at.x + 300.0, at.y + 200.0),
        PointerEventButton::Left,
    );
    let ev = events.borrow();
    assert!(
        ev.iter().any(|e| e == "drag 0") && ev.iter().any(|e| e == "drop 0"),
        "{ev:?}"
    );
}
