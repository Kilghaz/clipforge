//! Accessibility lint (M8): every interactive element a screen reader can
//! reach has a name. Walks the component gallery (every component in every
//! state), the main window and the export window with the testing backend.

use i_slint_backend_testing::{AccessibleRole, ElementQuery, ElementRoot};
use slint::ComponentHandle;

use crate::ui;
use ui::{ExportState, ExportWindow, GalleryWindow, MainWindow, SettingsWindow};

const INTERACTIVE: [AccessibleRole; 9] = [
    AccessibleRole::Button,
    AccessibleRole::Checkbox,
    AccessibleRole::Combobox,
    AccessibleRole::Slider,
    AccessibleRole::Spinbox,
    AccessibleRole::Switch,
    AccessibleRole::TextInput,
    AccessibleRole::ListItem,
    AccessibleRole::Tab,
];

/// Interactive, visible elements without a name (label, or placeholder for
/// text inputs), described by type and id for the failure message.
fn unnamed(root: &impl ElementRoot) -> Vec<String> {
    ElementQuery::from_root(root)
        .match_predicate(|e| {
            e.accessible_role()
                .is_some_and(|r| INTERACTIVE.contains(&r))
                && e.size().width > 0.0
                && e.size().height > 0.0
                && e.computed_opacity() > 0.0
        })
        .find_all()
        .into_iter()
        .filter(|e| {
            let label = e.accessible_label().unwrap_or_default();
            let placeholder = e.accessible_placeholder_text().unwrap_or_default();
            label.trim().is_empty() && placeholder.trim().is_empty()
        })
        .map(|e| {
            format!(
                "{:?} {} #{} at {:?}",
                e.accessible_role().unwrap(),
                e.type_name().unwrap_or_default(),
                e.id().unwrap_or_default(),
                e.absolute_position()
            )
        })
        .collect()
}

fn init() {
    i_slint_backend_testing::init_no_event_loop();
}

#[test]
fn every_gallery_control_has_an_accessible_name() {
    init();
    let g = GalleryWindow::new().unwrap();
    slint::select_bundled_translation("en").unwrap();
    g.window().set_size(slint::LogicalSize::new(1480.0, 2400.0));
    g.show().unwrap();
    let missing = unnamed(&g);
    assert!(
        missing.is_empty(),
        "controls without a name:\n{}",
        missing.join("\n")
    );
}

#[test]
fn every_main_window_control_has_an_accessible_name() {
    init();
    let w = MainWindow::new().unwrap();
    slint::select_bundled_translation("en").unwrap();
    w.window().set_size(slint::LogicalSize::new(1400.0, 860.0));
    w.show().unwrap();
    let missing = unnamed(&w);
    assert!(
        missing.is_empty(),
        "controls without a name:\n{}",
        missing.join("\n")
    );
}

/// The inspector in its clip, text and music states.
#[test]
fn every_inspector_control_has_an_accessible_name() {
    init();
    let w = MainWindow::new().unwrap();
    slint::select_bundled_translation("en").unwrap();
    w.window().set_size(slint::LogicalSize::new(1400.0, 860.0));
    w.show().unwrap();
    let e = w.global::<ui::EditorState>();
    e.set_clip_count(3);
    e.set_selected_count(1);
    let clip = unnamed(&w);
    assert!(clip.is_empty(), "clip inspector:\n{}", clip.join("\n"));
    e.set_selected_count(0);
    e.set_text_selected_count(1);
    let text = unnamed(&w);
    assert!(text.is_empty(), "text inspector:\n{}", text.join("\n"));
    e.set_text_selected_count(0);
    e.set_music_selected(true);
    let music = unnamed(&w);
    assert!(music.is_empty(), "music inspector:\n{}", music.join("\n"));
}

#[test]
fn every_export_window_control_has_an_accessible_name() {
    init();
    let w = ExportWindow::new().unwrap();
    slint::select_bundled_translation("en").unwrap();
    w.global::<ExportState>().set_export_advanced_open(true);
    w.window().set_size(slint::LogicalSize::new(520.0, 760.0));
    w.show().unwrap();
    let missing = unnamed(&w);
    assert!(
        missing.is_empty(),
        "controls without a name:\n{}",
        missing.join("\n")
    );
}

/// Status that changes on its own is announced: InfoBars are polite live
/// regions.
#[test]
fn info_bars_are_live_regions() {
    init();
    let g = GalleryWindow::new().unwrap();
    g.window().set_size(slint::LogicalSize::new(1480.0, 2400.0));
    g.show().unwrap();
    let bars = ElementQuery::from_root(&g)
        .match_type_name("InfoBar")
        .find_all();
    assert!(!bars.is_empty(), "the gallery shows InfoBars");
    for bar in bars {
        assert_eq!(
            bar.accessible_live_region(),
            Some(i_slint_backend_testing::AccessibleLiveness::Polite)
        );
    }
}

#[test]
fn every_settings_window_control_has_an_accessible_name() {
    init();
    let w = SettingsWindow::new().unwrap();
    slint::select_bundled_translation("en").unwrap();
    w.window().set_size(slint::LogicalSize::new(520.0, 400.0));
    w.show().unwrap();
    let missing = unnamed(&w);
    assert!(
        missing.is_empty(),
        "controls without a name:\n{}",
        missing.join("\n")
    );
}

/// #30: a scored photo cell exposes the sharpness badge with its word and
/// number; the "Blurry only" toggle has a name.
#[test]
fn sharpness_badge_and_blurry_toggle_are_named() {
    use crate::support::window;
    use crate::ui::{GridRow, LibraryState, MediaCell};
    use i_slint_backend_testing::ElementHandle;
    use slint::{ModelRc, VecModel};

    let w = window();
    let l = w.global::<LibraryState>();
    let cell = |index: i32, sharpness: i32, score: i32| MediaCell {
        index,
        title: format!("IMG_{index}.jpg").into(),
        kind: 0,
        sharpness,
        sharpness_score: score,
        ..MediaCell::default()
    };
    l.set_rows(ModelRc::new(VecModel::from(vec![GridRow {
        cells: ModelRc::new(VecModel::from(vec![
            cell(0, 2, 18),
            cell(1, 0, 82),
            cell(2, -1, 0),
        ])),
        folders: ModelRc::default(),
    }])));
    l.set_total_count(3);
    for label in [
        "Too blurry – sharpness 18",
        "Sharp – sharpness 82",
        "Blurry only",
    ] {
        assert_eq!(
            ElementHandle::find_by_accessible_label(&w, label).count(),
            1,
            "{label}"
        );
    }
    assert_eq!(
        ElementHandle::find_by_accessible_label(&w, "Slightly blurry – sharpness 41").count(),
        0
    );
}
