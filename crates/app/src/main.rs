//! ClipForge desktop application entry point.
//!
//! This crate is deliberately thin: it owns the Slint window, the persisted
//! [`settings::Settings`] and the glue between UI callbacks and the core
//! crates. No domain logic lives here.

// Slint-generated code contains `unsafe`; the workspace-wide `deny` still
// applies to the hand-written code in this crate.
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]
// No console window next to the release app on Windows (#8); debug builds keep it.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod about;
mod drop;
mod editor_ui;
mod editor_view;
mod export_view;
mod format;
mod generate_view;
mod language;
mod library_ui;
mod library_view;
mod lru;
mod player;
mod preview_worker;
mod projects;
mod projects_ui;
mod reentry;
mod session;
mod settings;
mod text_view;
mod window_chrome;

use anyhow::{Context, Result};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use clipforge_jobs::Scheduler;
use clipforge_library::Library;
use clipforge_media::Backends;
use clipforge_platform::AppDirs;
use slint::{ComponentHandle, ModelRc, VecModel};
use tracing::{info, warn};

/// Generated Slint bindings. Lints are relaxed here only because the code is
/// generated; hand-written code keeps the workspace lints.
mod ui {
    #![allow(
        // Generated with element debug info (debug builds) it contains
        // `todo!()` in paths the app never takes.
        clippy::todo,
        missing_debug_implementations,
        unreachable_pub,
        clippy::all,
        clippy::pedantic,
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::todo,
        clippy::unimplemented,
        clippy::dbg_macro
    )]
    slint::include_modules!();
}
use ui::{MainWindow, Strings};

fn main() -> Result<()> {
    // Windows release builds have no console; reuse the shell's so RUST_LOG output shows (#8).
    clipforge_platform::attach_parent_console();

    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .init();

    let dirs = AppDirs::standard().context("cannot determine home directory")?;
    dirs.ensure_exist()?;
    // Crash reports go next to the autosave; the marker tells the next
    // start whether this session ended cleanly.
    session::install_crash_reporter(dirs.data.clone());
    let (marker, crashed) = session::Marker::acquire(&dirs.data);
    if crashed {
        warn!("the previous session did not end cleanly; recovering");
    }
    let store = settings::SettingsStore::new(dirs.settings_file());
    let current = Rc::new(RefCell::new(store.load()));
    info!(current = ?current.borrow(), "settings loaded");

    let window = MainWindow::new()?;
    // Must run after the first component exists.
    language::apply(current.borrow().language);

    window
        .global::<ui::Shell>()
        .set_macos(cfg!(target_os = "macos"));

    // Settings: a separate window, created hidden, shown by the gear, the
    // menu or Cmd/Ctrl+,.
    let settings_window = ui::SettingsWindow::new()?;
    settings_window
        .global::<ui::Shell>()
        .set_macos(cfg!(target_os = "macos"));
    let system_label = window.global::<Strings>().get_system_language();
    settings_window.set_language_options(ModelRc::new(VecModel::from(language::picker_options(
        &system_label,
    ))));
    settings_window.set_language_index(language::picker_index(current.borrow().language));
    {
        let main = window.as_weak();
        let weak = settings_window.as_weak();
        let current = Rc::clone(&current);
        let store = store.clone();
        settings_window.on_language_selected(move |index| {
            let pref = language::picker_preference(index);
            language::apply(pref);
            current.borrow_mut().language = pref;
            if let Err(e) = store.save(&current.borrow()) {
                warn!(error = %e, "could not save settings");
            }
            if let (Some(w), Some(m)) = (weak.upgrade(), main.upgrade()) {
                // Rebuild the picker so the "System language" entry is translated too.
                let label = m.global::<Strings>().get_system_language();
                w.set_language_options(ModelRc::new(VecModel::from(language::picker_options(
                    &label,
                ))));
            }
        });
        let weak = settings_window.as_weak();
        let main = window.as_weak();
        settings_window.on_close_window(move || {
            if let (Some(w), Some(m)) = (weak.upgrade(), main.upgrade()) {
                window_chrome::release_from_main(w.window(), m.window());
                let _ = w.hide();
            }
        });
        // The title bar's close button too: let go of the main window first.
        let weak = settings_window.as_weak();
        let main = window.as_weak();
        settings_window.window().on_close_requested(move || {
            if let (Some(w), Some(m)) = (weak.upgrade(), main.upgrade()) {
                window_chrome::release_from_main(w.window(), m.window());
            }
            slint::CloseRequestResponse::HideWindow
        });
        let weak = settings_window.as_weak();
        let main = window.as_weak();
        window.global::<ui::Shell>().on_open_settings(move || {
            if let Some(w) = weak.upgrade() {
                if let Err(e) = w.show() {
                    warn!(error = %e, "cannot show the settings window");
                }
                window_chrome::dark_title_bar(w.window());
                if let Some(m) = main.upgrade() {
                    window_chrome::keep_above_main(w.window(), m.window());
                }
            }
        });
    }
    // Help menu: the bundled licence report, and About (Windows; macOS
    // shows the system panel from the app menu, filled from the bundle).
    let licences = std::env::current_exe()
        .ok()
        .and_then(|exe| about::licences_path(&exe));
    window
        .global::<ui::Shell>()
        .set_licences_available(licences.is_some());
    let open_licences: Rc<dyn Fn()> = Rc::new(move || {
        if let Some(path) = &licences
            && let Err(e) = clipforge_platform::open_uri(&path.to_string_lossy())
        {
            warn!(error = %e, "cannot open the licence report");
        }
    });
    {
        let open = Rc::clone(&open_licences);
        window
            .global::<ui::Shell>()
            .on_open_licences(move || open());
    }
    let about_window = ui::AboutWindow::new()?;
    about_window
        .global::<ui::Shell>()
        .set_macos(cfg!(target_os = "macos"));
    about_window.set_app_version(env!("CARGO_PKG_VERSION").into());
    about_window.set_licences_available(window.global::<ui::Shell>().get_licences_available());
    about_window.on_open_licences(move || open_licences());
    {
        let weak = about_window.as_weak();
        let main = window.as_weak();
        about_window.on_close_window(move || {
            if let (Some(w), Some(m)) = (weak.upgrade(), main.upgrade()) {
                window_chrome::release_from_main(w.window(), m.window());
                let _ = w.hide();
            }
        });
        let weak = about_window.as_weak();
        let main = window.as_weak();
        about_window.window().on_close_requested(move || {
            if let (Some(w), Some(m)) = (weak.upgrade(), main.upgrade()) {
                window_chrome::release_from_main(w.window(), m.window());
            }
            slint::CloseRequestResponse::HideWindow
        });
        let weak = about_window.as_weak();
        let main = window.as_weak();
        window.global::<ui::Shell>().on_open_about(move || {
            if let Some(w) = weak.upgrade() {
                if let Err(e) = w.show() {
                    warn!(error = %e, "cannot show the about window");
                }
                window_chrome::dark_title_bar(w.window());
                if let Some(m) = main.upgrade() {
                    window_chrome::keep_above_main(w.window(), m.window());
                }
            }
        });
    }
    let workers =
        std::thread::available_parallelism().map_or(2, |n| n.get().saturating_sub(1).max(2));
    // Reading the installed fonts takes a moment; do it while the window
    // comes up so the first text does not wait.
    let _ = std::thread::Builder::new()
        .name("clipforge-fonts".into())
        .spawn(clipforge_render::text::preload_fonts);
    let scheduler = Arc::new(Scheduler::new(workers));
    let backends = Backends::discover();
    if backends.has_ffmpeg() {
        info!("ffmpeg found; video and HEIC support enabled");
    } else {
        warn!("ffmpeg not found; videos and HEIC files cannot be read");
    }
    // A damaged catalogue is moved aside and started fresh; say so.
    let (library, damaged_library) =
        Library::open_recovering(&dirs, backends.clone(), Arc::clone(&scheduler))
            .context("opening media library")?;
    let library = Arc::new(library);
    // Watched folders (ADR-0013): catch up with changes made while the
    // app was closed, then follow them live.
    library.rescan_watched();
    library.watch();
    // Settings > Watched folders: the list is read each time it opens.
    // `settings_opened` is filled later by parts that need the same moment.
    let settings_opened: SettingsHook = Rc::new(RefCell::new(None));
    {
        let opened = Rc::clone(&settings_opened);
        let refresh: Rc<dyn Fn()> = {
            let weak = settings_window.as_weak();
            let library = Arc::clone(&library);
            Rc::new(move || {
                if let Some(w) = weak.upgrade() {
                    let paths: Vec<slint::SharedString> = library
                        .catalogue()
                        .watched_roots()
                        .unwrap_or_default()
                        .into_iter()
                        .map(|r| r.path.display().to_string().into())
                        .collect();
                    w.set_watched_folders(ModelRc::new(VecModel::from(paths)));
                }
            })
        };
        let lib = Arc::clone(&library);
        let again = Rc::clone(&refresh);
        settings_window.on_stop_watching(move |index| {
            let roots = lib.catalogue().watched_roots().unwrap_or_default();
            if let Some(root) = usize::try_from(index).ok().and_then(|i| roots.get(i))
                && let Err(e) = lib.stop_watching(&root.path)
            {
                warn!(error = %e, "cannot stop watching");
            }
            again();
        });
        let weak = settings_window.as_weak();
        let main = window.as_weak();
        window.global::<ui::Shell>().on_open_settings(move || {
            refresh();
            let hook = opened.borrow().clone();
            if let Some(hook) = hook {
                hook();
            }
            if let Some(w) = weak.upgrade() {
                if let Err(e) = w.show() {
                    warn!(error = %e, "cannot show the settings window");
                }
                window_chrome::dark_title_bar(w.window());
                if let Some(m) = main.upgrade() {
                    window_chrome::keep_above_main(w.window(), m.window());
                }
            }
        });
    }
    // Transitions follow the system's "reduce motion" setting (DESIGN.md §2).
    window
        .global::<ui::Theme>()
        .set_reduce_motion(clipforge_platform::reduce_motion());
    let library_controller = library_ui::LibraryController::new(&window, Arc::clone(&library));
    if let Some(old) = damaged_library {
        let state = window.global::<ui::LibraryState>();
        state.set_rebuilt_visible(true);
        state.on_show_old_library(move || {
            if let Err(e) = clipforge_platform::reveal_in_file_manager(&old) {
                warn!(error = %e, "cannot show the old library file");
            }
        });
    }
    drop::install(&window, &library_controller);
    let library_for_projects = Arc::clone(&library);
    let editor_controller =
        editor_ui::EditorController::new(&window, library, scheduler, backends, dirs, crashed);
    library_controller.connect_editor(
        editor_controller.add_media_handle(),
        editor_controller.preview_thumb_handle(),
        editor_controller.drop_hover_handle(),
        editor_controller.drop_insert_handle(),
    );
    library_controller.connect_media_fixed(editor_controller.media_fixed_handle());
    library_controller.connect_show_in_timeline(editor_controller.show_in_timeline_handle());
    editor_controller.connect_picture_menu(library_controller.picture_menu_handle());
    library_controller.connect_collage(
        editor_controller.add_as_collage_handle(),
        editor_controller.add_to_collage_handle(),
        editor_controller.collage_hover_handle(),
    );
    editor_controller.connect_used(library_controller.used_handle());
    editor_controller.init_snapping(current.borrow().snap_texts);
    // "Generate music" (#18, ADR-0019): the API key lives in the OS
    // keychain; settings remember only the model.
    let keys: Arc<dyn clipforge_platform::SecretStore> =
        Arc::new(clipforge_platform::OsKeychain::elevenlabs_key());
    {
        let current = Rc::clone(&current);
        let store = store.clone();
        let model = current.borrow().music_model.clone();
        editor_controller.connect_music_generation(
            Arc::clone(&keys),
            &model,
            Rc::new(move |id| {
                if current.borrow().music_model != id {
                    current.borrow_mut().music_model = id;
                    if let Err(e) = store.save(&current.borrow()) {
                        warn!(error = %e, "could not save settings");
                    }
                }
            }),
        );
    }
    elevenlabs_settings(
        &settings_window,
        &settings_opened,
        keys,
        editor_controller.music_key_changed_handle(),
    );
    {
        let current = Rc::clone(&current);
        let store = store.clone();
        editor_controller.connect_snapping_changed(Rc::new(move |on| {
            current.borrow_mut().snap_texts = on;
            if let Err(e) = store.save(&current.borrow()) {
                warn!(error = %e, "could not save settings");
            }
        }));
    }
    // The project browser (ADR-0014): File > Open, Close project, and at
    // startup when there is nothing to reopen.
    let projects_controller = projects_ui::ProjectsController::new(
        &window,
        editor_controller.store(),
        Arc::clone(&library_for_projects),
        editor_controller.project_handles(),
    );
    let mut browser_at_start = None;
    if let Some(pc) = &projects_controller {
        editor_controller.connect_browser(pc.show_handle());
        if editor_controller.wants_browser_at_start() {
            browser_at_start = Some(pc.show_handle());
        }
    }
    // `clipforge <project>`: Windows "Open with", shortcuts, the command line.
    if let Some(project) = std::env::args_os()
        .nth(1)
        .map(std::path::PathBuf::from)
        .filter(|p| p.is_file())
    {
        editor_controller.open_path(project);
    }
    if let Ok(paths) = std::env::var("CLIPFORGE_IMPORT") {
        library_controller.import(paths.split(':').map(std::path::PathBuf::from).collect());
    }

    window.show()?;
    window_chrome::dark_title_bar(window.window());
    // The browser opens once the main window exists, so it can be owned by
    // it (and does not open behind it).
    if let Some(show) = browser_at_start {
        slint::Timer::single_shot(std::time::Duration::ZERO, move || show());
    }
    slint::run_event_loop()?;
    let _ = window.hide();
    editor_controller.flush_autosave();
    editor_controller.shutdown_music_generation();
    marker.release();
    drop(library_controller);
    drop(editor_controller);
    Ok(())
}

/// Runs when the Settings window opens.
type SettingsHook = Rc<RefCell<Option<Rc<dyn Fn()>>>>;

/// Settings > Music generation: enter, change or remove the ElevenLabs API
/// key. The page learns only whether a key is set and its last characters.
fn elevenlabs_settings(
    settings_window: &ui::SettingsWindow,
    on_open: &SettingsHook,
    keys: Arc<dyn clipforge_platform::SecretStore>,
    changed: Rc<dyn Fn()>,
) {
    let show: Rc<dyn Fn(Option<bool>)> = {
        let weak = settings_window.as_weak();
        let keys = Arc::clone(&keys);
        // `Some(ok)` after a save or remove: show whether the keychain took it.
        Rc::new(move |result| {
            let Some(w) = weak.upgrade() else { return };
            let key = keys.get().unwrap_or_else(|e| {
                warn!(error = %e, "cannot read the ElevenLabs key");
                None
            });
            w.set_elevenlabs_key_set(key.is_some());
            w.set_elevenlabs_key_hint(
                key.as_deref()
                    .map(generate_view::key_hint)
                    .unwrap_or_default()
                    .into(),
            );
            if let Some(ok) = result {
                w.set_elevenlabs_key_error(!ok);
                if ok {
                    w.set_elevenlabs_changing(false);
                }
            }
        })
    };
    {
        let keys = Arc::clone(&keys);
        let show = Rc::clone(&show);
        let changed = Rc::clone(&changed);
        settings_window.on_save_elevenlabs_key(move |input| {
            let Some(key) = generate_view::normalize_key(&input) else {
                return;
            };
            let ok = keys
                .set(&key)
                .inspect_err(|e| warn!(error = %e, "cannot store the ElevenLabs key"))
                .is_ok();
            show(Some(ok));
            changed();
        });
    }
    {
        let show = Rc::clone(&show);
        settings_window.on_remove_elevenlabs_key(move || {
            let ok = keys
                .delete()
                .inspect_err(|e| warn!(error = %e, "cannot remove the ElevenLabs key"))
                .is_ok();
            show(Some(ok));
            changed();
        });
    }
    settings_window.on_open_elevenlabs_keys(|| {
        if let Err(e) = clipforge_platform::open_uri(editor_ui::API_KEYS_URL) {
            warn!(error = %e, "cannot open the ElevenLabs website");
        }
    });
    // Read the key state when Settings opens, not at start-up: the
    // keychain may ask the user for permission.
    *on_open.borrow_mut() = Some(Rc::new(move || show(None)));
}
