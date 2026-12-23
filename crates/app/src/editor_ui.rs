//! Glue between the Slint `EditorState` global and the core project model.
//!
//! Everything runs on the UI thread except export, which is a job. The
//! project is mutated only through `History::apply`.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use clipforge_core::project::{Transition, TransitionKind};
use clipforge_core::timeline::total_duration;
use clipforge_core::{Aspect, Command, Fit, History, MediaId, Project, ProjectSettings, Ticks};
use clipforge_jobs::{Priority, Scheduler};
use clipforge_library::{Library, ThumbLevel};
use clipforge_media::{Backends, FfmpegCli};
use clipforge_platform::AppDirs;
use clipforge_render::{Frame, SourceProvider};
use slint::{ComponentHandle, Model, ModelRc, SharedString, Timer, TimerMode, VecModel};
use tracing::{info, warn};

use crate::editor_view::{
    self, Nudge, Selection, clip_nav, clips_for, layout, media_ref_for, nudge_target,
};
use crate::format;
use crate::lru::ByteLru;
use crate::player::Player;
use crate::preview_worker::PreviewWorker;
use crate::reentry::run_or_defer;
use crate::session;
use crate::ui::{EditorState, ExportState, ExportWindow, MainWindow, TimelineClip};

mod cell_menu;
mod collage;
mod export;
mod files;
mod framing;
mod gallery;
mod generate;
mod gestures;
mod library_sync;
mod missing;
mod music_titles;
mod preview;
mod sharpness;
mod snapping;
mod songs;
mod texts;
mod transform;

use export::ExportRun;
use files::adopt_fixes;
pub(crate) use generate::{API_KEYS_URL, KeyOp};
use gestures::{TransitionDrag, TrimState};
use preview::PreviewSources;

const AUTOSAVE_DELAY: Duration = Duration::from_secs(3);
/// Memory for decoded preview stills (about 250 photos at 960 px).
const PREVIEW_IMAGE_BUDGET: u64 = 512 * 1024 * 1024;
/// Memory for timeline thumbnails (the strip shows a few dozen at once).
const STRIP_THUMB_BUDGET: u64 = 96 * 1024 * 1024;
/// How long a status message stays in the transport bar.
const STATUS_VISIBLE: Duration = Duration::from_secs(5);
const PREVIEW_MIN_INTERVAL: Duration = Duration::from_millis(33);

pub(crate) struct EditorController {
    inner: Rc<RefCell<Inner>>,
    _timer: Timer,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

struct Inner {
    /// The app-managed projects folder (ADR-0014).
    store: Rc<crate::projects::ProjectStore>,
    /// Shows the project browser (File > Open, Close project, startup).
    show_browser: Option<Rc<dyn Fn()>>,
    /// Nothing could be reopened at startup: the browser should show.
    startup_browser: bool,
    /// Library hook: the media the project uses (badge, "Unused only").
    used_hook: Option<Rc<dyn Fn(std::collections::HashSet<MediaId>)>>,
    window: slint::Weak<MainWindow>,
    library: Arc<Library>,
    scheduler: Arc<Scheduler>,
    backends: Backends,
    dirs: AppDirs,
    project: Project,
    history: History,
    selection: Selection,
    project_path: Option<PathBuf>,
    playhead: Ticks,
    playing: bool,
    last_tick: Instant,
    pps: f32,
    preview: Arc<PreviewSources>,
    worker: PreviewWorker,
    /// Immutable copy of the project handed to the preview worker; refreshed
    /// after every change.
    snapshot: Arc<Project>,
    /// Project frame index last rendered while playing, for pacing.
    last_played_frame: i64,
    clips_model: Rc<VecModel<TimelineClip>>,
    /// Text lane and preview overlay rows. Updated in place: replacing the
    /// model would rebuild the elements, including the one being dragged.
    text_blocks_model: Rc<VecModel<crate::ui::TextBlockView>>,
    /// Music lane blocks, updated in place for the same reason.
    song_blocks_model: Rc<VecModel<crate::ui::SongBlockView>>,
    preview_texts_model: Rc<VecModel<crate::ui::PreviewText>>,
    /// Timeline thumbnails, within `STRIP_THUMB_BUDGET`.
    strip_thumbs: ByteLru<MediaId, slint::Image>,
    preview_dirty: bool,
    last_preview: Instant,
    /// A preview frame is on screen (kept while the next photo loads).
    preview_shown: bool,
    dirty_since: Option<Instant>,
    last_prune: Instant,
    /// When the status message was set; cleared after `STATUS_VISIBLE`.
    status_since: Option<Instant>,
    drag: Option<(usize, bool)>,
    /// Pointer x of the first move of a clip drag.
    drag_from: Option<f32>,
    /// The clip drag passed the threshold (`DRAG_THRESHOLD`).
    drag_live: bool,
    /// A single clip moved within its free space (in place), shown live.
    shifted: Option<Vec<clipforge_core::Clip>>,
    /// Transition line drag in progress.
    transition_drag: Option<TransitionDrag>,
    /// Trim gesture in progress: shown live, committed on release.
    trim: Option<TrimState>,
    export: Option<ExportRun>,
    /// The last finished export, for "Show in Finder".
    last_export: Option<PathBuf>,
    /// Where the text track was right-clicked (time, lane).
    text_menu_at: (Ticks, u8),
    /// The separate export window, created hidden at start.
    export_window: Option<ExportWindow>,
    /// App menu "Project settings…" (title, event date, orientation).
    project_window: Option<crate::ui::ProjectSettingsWindow>,
    export_window_visible: bool,
    /// Waiting for the sharpness scores before the export may start (#30):
    /// the output size they are scored at.
    export_check: Option<(u32, u32)>,
    /// The clips the blurry-photos warning lists, row by row.
    export_blurry: Vec<clipforge_core::ClipId>,
    /// Whether the OS plays HEVC; checked once in the background.
    hevc_playback: Arc<std::sync::OnceLock<Option<bool>>>,
    /// Selected songs (the inspector shows the music); exclusive with
    /// clips and texts.
    song_selection: Vec<clipforge_core::SongId>,
    /// A move or trim on the music lane in progress.
    song_drag: Option<crate::song_view::SongDrag>,
    pending_songs: music_titles::PendingSongs,
    /// "Generate music" (#18): its window, job, preview and result.
    music_gen: generate::MusicGen,
    /// Selected texts (exclusive with clips and music).
    text_selection: Vec<clipforge_core::TextId>,
    /// A text drag on the preview or the lane in progress.
    text_drag: Option<texts::TextDrag>,
    /// Texts snap to clip edges (app setting, mirrored to `EditorState`).
    snapping: bool,
    /// Called with the new snapping state so `main` can save it.
    snapping_hook: Option<Rc<dyn Fn(bool)>>,
    /// #27: the monitor shows the transform handles (one photo selected).
    transform_mode: bool,
    /// #27: the clip transform mode was entered on; it ends when another
    /// clip (or none) is the selected photo.
    transform_clip: Option<clipforge_core::ClipId>,
    /// The collage cell transform mode edits (#34); `None` for a single clip.
    transform_cell: Option<usize>,
    /// #27: the drag of the picture or a handle in progress.
    transform_drag: Option<transform::TransformDrag>,
    /// The text being edited in place on the preview.
    editing_text: Option<clipforge_core::TextId>,
    /// Keyboard focus on the text lane.
    text_focus: Option<clipforge_core::TextId>,
    /// Clips cut or copied, with the media they show (for pasting into
    /// another project too).
    clipboard: Vec<clipforge_core::Clip>,
    clipboard_media: Vec<clipforge_core::MediaRef>,
    /// "Copy text style": the look for "Paste text style".
    copied_look: Option<crate::text_view::TextLook>,
    /// The collage the inspector shows (a new one drops a picked cell).
    collage_shown: Option<clipforge_core::ClipId>,
    /// Library hook preparing the picture menu for a picture.
    picture_menu: Option<Rc<dyn Fn(MediaId)>>,
    /// Opens the crop area window for a photo (#26); set by the library.
    open_crop: Option<Rc<dyn Fn(MediaId)>>,
    open_retouch: Option<Rc<dyn Fn(MediaId)>>,
    /// Told the photos whose crop area an undo or redo wrote back to the
    /// library (#26); set by the library.
    fixes_restored: Option<Rc<dyn Fn(Vec<MediaId>)>>,
    /// The collage clip and cell the picture menu is open for.
    menu_cell: Option<(clipforge_core::ClipId, usize)>,
    /// Lays texts out for hit boxes on the preview; created on first use
    /// (the font catalogue loads in the background at start-up).
    text_measure: std::cell::OnceCell<clipforge_render::text::TextRenderer>,
    /// The text block gallery in the library pane (#16).
    gallery: gallery::Gallery,
    /// Timeline sharpness scores and their jobs (#30).
    sharp: sharpness::Sharpness,
    /// Media whose file is missing and the checks that find them (#43).
    missing: missing::MissingFiles,
}

impl EditorController {
    pub(crate) fn new(
        window: &MainWindow,
        library: Arc<Library>,
        scheduler: Arc<Scheduler>,
        backends: Backends,
        dirs: AppDirs,
        crashed: bool,
    ) -> Self {
        let clips_model = Rc::new(VecModel::default());
        let state = window.global::<EditorState>();
        state.set_clips(ModelRc::from(Rc::clone(&clips_model)));
        let text_blocks_model = Rc::new(VecModel::default());
        state.set_text_blocks(ModelRc::from(Rc::clone(&text_blocks_model)));
        let song_blocks_model = Rc::new(VecModel::default());
        state.set_song_blocks(ModelRc::from(Rc::clone(&song_blocks_model)));
        let preview_texts_model = Rc::new(VecModel::default());
        state.set_preview_texts(ModelRc::from(Rc::clone(&preview_texts_model)));

        // Resume the last session: project, its file and unsaved state.
        let mut project = Project::new();
        let mut project_path = None;
        let mut history = History::new();
        let mut saved_at_ms = 0;
        let restored = std::fs::read_to_string(dirs.data.join(session::SESSION_FILE))
            .ok()
            .and_then(|text| session::Session::decode(&text));
        let recovered_work = restored.is_some();
        let restored_ok = restored.is_some();
        if let Some((s, mut p)) = restored {
            info!(clips = p.clips.len(), crashed, "resumed the last session");
            adopt_fixes(&mut p, &library);
            project = p;
            project_path = s.project_path;
            saved_at_ms = s.saved_at_ms;
            if s.unsaved {
                history.mark_unsaved();
            }
        }
        // Projects live in the managed folder (ADR-0014).
        let store = Rc::new(
            crate::projects::ProjectStore::new(dirs.data.join("projects")).unwrap_or_else(|e| {
                warn!(error = %e, "cannot create the projects folder");
                crate::projects::ProjectStore::fallback(dirs.data.clone())
            }),
        );
        // A session from before managed projects points elsewhere: copy it in.
        if let Some(path) = project_path.clone()
            && path.is_file()
            && !store.is_managed(&path)
        {
            match store.import(&path, session::now_ms()) {
                Ok(p) => project_path = Some(p),
                Err(e) => warn!(error = %e, "cannot copy the project into the projects folder"),
            }
        }
        let startup_browser =
            crate::projects::startup(restored_ok.then_some((&project_path, &project)))
                == crate::projects::Startup::Browser;
        if startup_browser {
            project = Project::new();
            project_path = None;
            history = History::new();
        }
        if crashed {
            let report = session::latest_crash_report(&dirs.data, saved_at_ms);
            state.set_recovered_visible(true);
            // Only when a project actually came back (an empty session makes
            // the browser show instead).
            state.set_recovered_work(recovered_work && !startup_browser);
            state.set_crash_report_available(report.is_some());
            if let Some(path) = report {
                state.on_show_crash_report(move || {
                    if let Err(e) = clipforge_platform::reveal_in_file_manager(&path) {
                        warn!(error = %e, "cannot show the crash report");
                    }
                });
            }
        }

        let preview: Arc<PreviewSources> = Arc::new(PreviewSources::new(
            Arc::new(Player::new(
                FfmpegCli::discover(),
                clipforge_render::PREVIEW_LONG_EDGE,
            )),
            backends.clone(),
        ));
        let missing_source = Arc::clone(&preview);
        let export_window = ExportWindow::new()
            .inspect_err(|e| warn!(error = %e, "cannot create the export window"))
            .ok();
        if let Some(ew) = &export_window {
            ew.global::<crate::ui::Shell>()
                .set_macos(cfg!(target_os = "macos"));
        }
        let project_window = crate::ui::ProjectSettingsWindow::new()
            .inspect_err(|e| warn!(error = %e, "cannot create the project settings window"))
            .ok();
        if let Some(pw) = &project_window {
            pw.global::<crate::ui::Shell>()
                .set_macos(cfg!(target_os = "macos"));
        }
        let inner = Rc::new(RefCell::new(Inner {
            store,
            show_browser: None,
            startup_browser,
            used_hook: None,
            window: window.as_weak(),
            library,
            scheduler,
            backends,
            dirs,
            project,
            history,
            selection: Selection::default(),
            project_path,
            playhead: Ticks::ZERO,
            playing: false,
            last_tick: Instant::now(),
            pps: editor_view::DEFAULT_PIXELS_PER_SECOND,
            preview: Arc::clone(&preview),
            worker: PreviewWorker::start(
                Arc::clone(&preview) as Arc<dyn SourceProvider + Send + Sync>,
                Arc::new(move || missing_source.take_missing()),
            ),
            snapshot: Arc::new(Project::new()),
            last_played_frame: -1,
            clips_model,
            text_blocks_model,
            song_blocks_model,
            preview_texts_model,
            strip_thumbs: ByteLru::new(STRIP_THUMB_BUDGET),
            preview_dirty: true,
            last_preview: Instant::now() - PREVIEW_MIN_INTERVAL,
            preview_shown: false,
            dirty_since: None,
            last_prune: Instant::now(),
            status_since: None,
            drag: None,
            drag_from: None,
            drag_live: false,
            shifted: None,
            transition_drag: None,
            collage_shown: None,
            picture_menu: None,
            open_crop: None,
            open_retouch: None,
            fixes_restored: None,
            menu_cell: None,
            clipboard: Vec::new(),
            clipboard_media: Vec::new(),
            copied_look: None,
            trim: None,
            export: None,
            last_export: None,
            text_menu_at: (Ticks::ZERO, 0),
            export_window,
            project_window,
            export_window_visible: false,
            export_check: None,
            export_blurry: Vec::new(),
            hevc_playback: {
                let cell = Arc::new(std::sync::OnceLock::new());
                let fill = Arc::clone(&cell);
                let _ = std::thread::Builder::new()
                    .name("clipforge-hevc-check".into())
                    .spawn(move || {
                        let _ = fill.set(clipforge_platform::hevc_playback());
                    });
                cell
            },
            song_selection: Vec::new(),
            song_drag: None,
            pending_songs: music_titles::PendingSongs::default(),
            music_gen: generate::MusicGen::new(),
            text_selection: Vec::new(),
            text_drag: None,
            snapping: true,
            snapping_hook: None,
            transform_mode: false,
            transform_clip: None,
            transform_cell: None,
            transform_drag: None,
            editing_text: None,
            text_focus: None,
            text_measure: std::cell::OnceCell::new(),
            gallery: gallery::Gallery::new(window),
            sharp: sharpness::Sharpness::new(),
            missing: missing::MissingFiles::new(),
        }));
        gallery::wire(&inner, window);

        macro_rules! on {
            ($setter:ident, |$i:ident $(, $arg:ident)*| $body:expr) => {{
                let inner = Rc::clone(&inner);
                state.$setter(move |$($arg),*| {
                    #[allow(unused_mut)]
                    let mut $i = inner.borrow_mut();
                    $body
                });
            }};
        }
        on!(on_clip_pressed, |i, idx, shift, toggle| i
            .clip_pressed(idx, shift, toggle));
        on!(on_clip_dragged, |i, x, reorder| i.clip_dragged(x, reorder));
        on!(on_clip_released, |i, x, reorder| i
            .clip_released(x, reorder));
        on!(on_scrub, |i, x, invert| i.scrub(x, invert));
        on!(on_seek, |i, x| i.seek(x));
        on!(on_toggle_play, |i| i.toggle_play());
        on!(on_zoom_changed, |i, pps| {
            i.pps = pps;
            i.sync_timeline();
        });
        on!(on_select_all, |i| i.select_all());
        on!(on_clear_selection, |i| i.clear_selection());
        on!(on_clip_navigate, |i, forward, mode| i
            .clip_navigate(forward, mode));
        on!(on_toggle_focused_clip, |i| i.toggle_focused_clip());
        on!(on_nudge_clips, |i, later| i.nudge_clips(later));
        on!(on_strip_focus_entered, |i| i.strip_focus_entered());
        on!(on_delete_selected, |i| i.delete_selected());
        on!(on_duplicate_selected, |i| i.duplicate_selected());
        on!(on_undo, |i| i.undo());
        on!(on_redo, |i| i.redo());
        on!(on_duration_changed, |i, secs| i.set_duration(secs));
        on!(on_fit_changed, |i, idx| i.set_fit(idx));
        on!(on_transition_duration_changed, |i, secs| i
            .set_transition_duration(secs));
        on!(on_transition_changed, |i, idx, secs| i
            .set_transition(idx, secs));
        on!(on_rotate_selected, |i| i.rotate_selected());
        on!(on_crop_menu_clip, |i| i.crop_menu_clip());
        on!(on_crop_selected_clip, |i| i.crop_selected_clip());
        on!(on_retouch_menu_clip, |i| i.retouch_menu_clip());
        on!(on_retouch_selected_clip, |i| i.retouch_selected_clip());
        on!(on_transform_typed, |i, f, t| i.transform_typed(f, &t));
        on!(on_reset_transform, |i| i.reset_transform());
        on!(on_set_transform_mode, |i, on| i.set_transform_mode(on));
        state.on_monitor_wheel_zoom(editor_view::monitor::wheel_zoom);
        state.on_monitor_percent(|z| editor_view::monitor::percent_label(z).into());
        on!(on_transform_pointer, |i, k, x, y, n| i
            .transform_pointer(k, x, y, n));
        on!(on_preview_picture_double_clicked, |i, x, y| i
            .picture_double_clicked(x, y));
        on!(on_transform_menu_cell, |i| i.transform_menu_cell());
        on!(on_transform_nudge, |i, dx, dy, b| i
            .transform_nudge(dx, dy, b));
        on!(on_motion_changed, |i, idx| i.set_motion(idx));
        on!(on_shuffle_motion, |i| i.shuffle_motion());
        on!(on_aspect_changed, |i, idx| i.set_aspect(idx));
        on!(on_muted_changed, |i, muted| i.set_muted(muted));
        on!(on_volume_changed, |i, percent| i.set_volume(percent));
        on!(on_trim_dragged, |i, idx, left, x| i
            .trim_dragged(idx, left, x));
        on!(on_trim_released, |i, idx, left, x| i
            .trim_released(idx, left, x));
        on!(on_transition_dragged, |i, idx, x| i
            .transition_dragged(idx, x));
        on!(on_transition_released, |i, idx, x| i
            .transition_released(idx, x));
        on!(on_step_frames, |i, n| i.step_frames(n));
        on!(on_step_seconds, |i, secs| i.step_seconds(secs));
        on!(on_pause, |i| i.set_playing(false));
        on!(on_play, |i| i.set_playing(true));
        on!(on_new_project, |i| i.new_project());
        on!(on_close_project, |i| i.close_project());
        on!(on_open_project_settings, |i| i.open_project_settings());
        on!(on_set_snapping, |i, on| i.set_snapping(on));
        if let Some(pw) = inner.borrow().project_window.as_ref() {
            let target = Rc::clone(&inner);
            pw.on_name_edited(move |t| {
                let title = t.trim().to_owned();
                run_or_defer(&target, move |i| {
                    if title != i.project.name {
                        let event_date_ms = i.project.event_date_ms;
                        i.apply(Command::SetProjectInfo {
                            title,
                            event_date_ms,
                        });
                    }
                });
            });
            let target = Rc::clone(&inner);
            pw.on_event_picked(move |y, m, d| {
                let ms = crate::format::unix_ms_utc(
                    i64::from(y),
                    u32::try_from(m).unwrap_or(1),
                    u32::try_from(d).unwrap_or(1),
                    12,
                    0,
                );
                run_or_defer(&target, move |i| {
                    let title = i.project.name.clone();
                    i.apply(Command::SetProjectInfo {
                        title,
                        event_date_ms: Some(ms),
                    });
                });
            });
            let target = Rc::clone(&inner);
            pw.on_event_cleared(move || {
                run_or_defer(&target, |i| {
                    let title = i.project.name.clone();
                    i.apply(Command::SetProjectInfo {
                        title,
                        event_date_ms: None,
                    });
                });
            });
            let target = Rc::clone(&inner);
            pw.on_aspect_changed(move |idx| run_or_defer(&target, move |i| i.set_aspect(idx)));
            let target = Rc::clone(&inner);
            pw.on_close_window(move || run_or_defer(&target, Inner::close_project_settings));
            let target = Rc::clone(&inner);
            let weak = pw.as_weak();
            pw.window().on_close_requested(move || {
                // A typed title is kept, as with every other way of closing.
                if let Some(pw) = weak.upgrade() {
                    pw.invoke_commit();
                }
                if let Ok(i) = target.try_borrow() {
                    i.release_project_settings();
                }
                slint::CloseRequestResponse::HideWindow
            });
        }
        on!(on_open_project, |i| i.open_project());
        on!(on_save_project, |i| i.save_project());
        {
            // The dialogs below run a modal loop: pick with no borrow held.
            let inner = Rc::clone(&inner);
            state.on_save_project_as(move || {
                let (name, window) = {
                    let i = inner.borrow();
                    (i.copy_file_name(), i.window.clone())
                };
                let dialog = rfd::FileDialog::new().set_file_name(name);
                let dialog = match window.upgrade() {
                    Some(w) => crate::dialog_parent::parented(dialog, w.window()),
                    None => dialog,
                };
                if let Some(path) = dialog.save_file() {
                    inner.borrow_mut().write_copy(&path);
                }
            });
        }
        on!(on_open_export, |i| i.open_export());
        if let Some(ew) = inner.borrow().export_window.as_ref() {
            let es = ew.global::<ExportState>();
            macro_rules! on_export {
                ($setter:ident, |$i:ident| $body:expr) => {{
                    let inner = Rc::clone(&inner);
                    es.$setter(move || {
                        #[allow(unused_mut)]
                        let mut $i = inner.borrow_mut();
                        $body
                    });
                }};
            }
            {
                let inner = Rc::clone(&inner);
                es.on_export_start(move || {
                    let gate = inner.borrow_mut().export_begin();
                    if gate == export::ExportGate::Proceed {
                        export::prompt_and_run(&inner);
                    }
                });
            }
            {
                let inner = Rc::clone(&inner);
                es.on_export_proceed(move || export::prompt_and_run(&inner));
            }
            on_export!(on_blurry_cancel, |i| i.export_blurry_close());
            {
                let inner = Rc::clone(&inner);
                es.on_blurry_show(move |row| {
                    inner
                        .borrow_mut()
                        .export_blurry_show(usize::try_from(row).unwrap_or(usize::MAX));
                });
            }
            {
                let inner = Rc::clone(&inner);
                es.on_blurry_export_anyway(move || {
                    inner.borrow_mut().export_blurry_close();
                    export::prompt_and_run(&inner);
                });
            }
            on_export!(on_export_cancel, |i| i.export_cancel());
            on_export!(on_export_refresh, |i| i.export_options_changed());
            on_export!(on_export_reveal, |i| i.export_reveal());
            on_export!(on_close, |i| i.close_export());
            on_export!(on_open_hevc_store, |_i| {
                if let Err(e) = clipforge_platform::open_uri(clipforge_platform::HEVC_STORE_URI) {
                    warn!(error = %e, "cannot open the Microsoft Store");
                }
            });
            on_export!(on_layout_changed, |i| i.fit_export_window());
            // The title-bar close button hides; a running export keeps going.
            let closing = Rc::clone(&inner);
            ew.window().on_close_requested(move || {
                if let Ok(mut i) = closing.try_borrow_mut() {
                    i.release_export_window();
                    i.export_window_visible = false;
                }
                slint::CloseRequestResponse::HideWindow
            });
        }
        // Closing the main window quits: the export and settings windows
        // must not keep the app running on their own.
        {
            let closing = Rc::clone(&inner);
            window.window().on_close_requested(move || {
                // Quits unless an export runs; then the question decides.
                run_or_defer(&closing, Inner::request_quit);
                slint::CloseRequestResponse::KeepWindowShown
            });
        }
        {
            let quitting = Rc::clone(&inner);
            window.on_quit(move || run_or_defer(&quitting, Inner::request_quit));
        }
        on!(on_quit_cancel_export, |i| i.quit_cancel_export());
        on!(on_generate_music, |i| i.open_generate());
        if let Some(gw) = inner.borrow().music_gen.window() {
            let gs = gw.global::<crate::ui::GenerateState>();
            macro_rules! on_gen {
                ($setter:ident, |$i:ident $(, $arg:ident)*| $body:expr) => {{
                    let inner = Rc::clone(&inner);
                    gs.$setter(move |$($arg),*| {
                        run_or_defer(&inner, move |$i| {
                            $body;
                        });
                    });
                }};
            }
            on_gen!(on_edited, |i| i.gen_refresh());
            on_gen!(on_generate, |i| i.generate_start());
            on_gen!(on_cancel, |i| i.generate_cancel());
            on_gen!(on_add, |i| i.generate_add());
            on_gen!(on_discard, |i| i.generate_discard());
            on_gen!(on_toggle_play, |i, index| i.generate_toggle_play(index));
            on_gen!(on_use_suggestion, |i| i.generate_use_suggestion());
            on_gen!(on_open_settings, |i| i.generate_open_settings());
            on_gen!(on_open_terms, |_i| generate::open_terms());
            on_gen!(on_close, |i| i.close_generate());
            let closing = Rc::clone(&inner);
            gw.window().on_close_requested(move || {
                run_or_defer(&closing, Inner::generate_window_closing);
                slint::CloseRequestResponse::HideWindow
            });
        }
        on!(on_add_text, |i| i.add_text());
        on!(on_text_lane_focus_entered, |i| i.text_lane_focus_entered());
        on!(on_text_lane_navigate, |i, forward, mode| i
            .text_lane_navigate(forward, mode));
        on!(on_text_lane_shift_time, |i, frames| i
            .text_shift_time(frames));
        on!(on_text_select_all, |i| i.text_select_all());
        on!(on_text_lane_activate, |i| i.text_lane_activate());
        on!(
            on_text_lane_pressed,
            |i, idx, shift, toggle, code, x, row| i
                .text_lane_pressed(idx, shift, toggle, code, x, row)
        );
        on!(on_text_lane_dragged, |i, x, row, invert| i
            .text_lane_dragged(x, row, invert));
        on!(on_text_lane_context, |i, idx, x, lane| i
            .text_lane_context(idx, x, lane));
        on!(on_text_lane_add_here, |i| i.text_lane_add_here());
        on!(on_clip_context, |i, idx| i.clip_context(idx));
        on!(on_trim_typed, |i, start, end| i.trim_typed(&start, &end));
        on!(on_cut_clips, |i| i.cut_clips());
        on!(on_copy_clips, |i| {
            i.copy_clips();
        });
        on!(on_paste_clips, |i| i.paste_clips());
        on!(on_copy_text_style, |i| i.copy_text_style());
        on!(on_paste_text_style, |i| i.paste_text_style());
        on!(on_sort_clips_by_date, |i| {
            let indices = i.targets();
            if let Some(cmd) = editor_view::sort_by_date(&i.project, &indices) {
                i.apply(cmd);
                i.preview_dirty = true;
            }
        });
        on!(on_reverse_clips, |i| {
            let indices = i.targets();
            if let Some(cmd) = editor_view::reverse_order(i.project.clips.len(), &indices) {
                i.apply(cmd);
                i.preview_dirty = true;
            }
        });
        on!(on_text_start_typed, |i, text| i.text_start_typed(&text));
        on!(on_strip_menu_key, |i| {
            let focus = i
                .selection
                .focus_index(&i.project.clips)
                .and_then(|f| i32::try_from(f).ok())
                .unwrap_or(-1);
            i.clip_context(focus);
        });
        on!(on_remove_gaps, |i| i.remove_gaps());
        on!(on_text_lane_shift, |i, delta| i.text_lane_shift(delta));
        on!(on_text_released, |i| i.text_released());
        on!(on_text_lane_double_clicked, |i, x| i
            .text_lane_double_clicked(x));
        on!(on_preview_text_pressed, |i, idx, code, nx, ny| i
            .preview_text_pressed(idx, code, nx, ny));
        on!(on_preview_text_dragged, |i, nx, ny| i
            .preview_text_dragged(nx, ny));
        on!(on_preview_background_pressed, |i| i
            .preview_background_pressed());
        on!(on_preview_text_double_clicked, |i, idx| i
            .begin_inline_edit(idx));
        on!(on_edit_selected_text, |i| i.edit_selected_text());
        on!(on_inline_edit_finished, |i| i.end_inline_edit());
        on!(on_text_typed, |i, text| i.text_typed(&text));
        on!(on_text_typing_done, |i| i.text_typing_done());
        on!(on_text_nudge, |i, dx, dy, large| i
            .text_nudge(dx, dy, large));
        on!(on_text_font_changed, |i, name| i.text_font(&name));
        on!(on_text_font_search, |i, query| i.text_font_search(&query));
        on!(on_text_points_changed, |i, pt| i.text_points(pt));
        on!(on_text_underline_changed, |i, on| i.text_underline(on));
        on!(on_text_bold_changed, |i, on| i.text_bold(on));
        on!(on_text_italic_changed, |i, on| i.text_italic(on));
        on!(on_text_align_changed, |i, idx| i.text_align(idx));
        on!(on_text_color_changed, |i, idx| i.text_color(idx));
        on!(on_text_box_changed, |i, on| i.text_box(on));
        on!(on_text_box_color_changed, |i, idx| i.text_box_color(idx));
        on!(on_text_shadow_changed, |i, on| i.text_shadow(on));
        on!(on_text_duration_changed, |i, v| i.text_duration(v));
        on!(on_text_enter_changed, |i, idx, secs| i
            .text_enter(idx, secs));
        on!(on_text_exit_changed, |i, idx, secs| i.text_exit(idx, secs));
        on!(on_text_enter_duration_changed, |i, secs| i
            .text_enter_duration(secs));
        on!(on_text_exit_duration_changed, |i, secs| i
            .text_exit_duration(secs));
        on!(on_title_background_changed, |i, idx| i
            .title_background_changed(idx));
        on!(on_add_opening_title, |i| i.add_title(false));
        on!(on_add_closing_card, |i| i.add_title(true));
        on!(on_music_lane_pressed, |i| i.music_lane_pressed());
        {
            let inner = Rc::clone(&inner);
            state.on_add_music(move || {
                let window = inner.borrow().window.clone();
                let dialog = rfd::FileDialog::new().add_filter("Audio", &Inner::audio_extensions());
                let dialog = match window.upgrade() {
                    Some(w) => crate::dialog_parent::parented(dialog, w.window()),
                    None => dialog,
                };
                if let Some(picked) = dialog.pick_files()
                    && !picked.is_empty()
                {
                    inner.borrow_mut().add_music(picked);
                }
            });
        }
        on!(on_remove_all_songs, |i| i.remove_all_songs());
        on!(on_song_remove, |i, idx| i.song_remove(idx));
        on!(on_song_pressed, |i, idx, shift, toggle, code, x| i
            .song_pressed(idx, shift, toggle, code, x));
        on!(on_song_dragged, |i, x, invert| i.song_dragged(x, invert));
        on!(on_song_released, |i| i.song_released());
        on!(on_song_context, |i, idx| i.song_context(idx));
        on!(on_split_songs, |i| i.split_songs_at_playhead());
        on!(on_music_volume_changed, |i, v| i.music_volume(v));
        on!(on_music_fades_changed, |i, fade_in, fade_out| i
            .music_fades(fade_in, fade_out));
        on!(on_music_loop_changed, |i, on| i.music_loop(on));
        on!(on_music_duck_changed, |i, on| i.music_duck(on));
        on!(on_fit_to_music, |i| i.fit_to_music());
        on!(on_collage_layout_changed, |i, idx| i
            .collage_layout_changed(idx));
        on!(on_collage_swap, |i, a, b| i.collage_swap(a, b));
        on!(on_collage_drop, |i, from, x, y| i.collage_drop(from, x, y));
        on!(on_collage_spacing_changed, |i, idx| i
            .collage_spacing_changed(idx));
        on!(on_collage_background_changed, |i, idx| i
            .collage_background_changed(idx));
        on!(on_make_collage, |i| i.make_collage());
        on!(on_split_collage, |i| i.split_collage());
        on!(on_add_collage, |i| i.add_empty_collage());
        on!(on_collage_remove, |i, cell| i.collage_remove(cell));
        on!(on_collage_cell_context, |i, cell| i
            .collage_cell_context(cell));
        on!(on_clip_context_at, |i, index, x, y| i
            .clip_context_at(index, x, y));
        on!(on_cell_menu_remove, |i| i.cell_menu_remove());
        on!(on_cell_rotate, |i, dir| i.cell_rotate(dir));

        let timer = Timer::default();
        {
            let inner = Rc::clone(&inner);
            timer.start(TimerMode::Repeated, Duration::from_millis(16), move || {
                // A native modal loop (file dialog, menu, a window being
                // created) can fire timers while the editor is busy further
                // down the stack: skip this tick then.
                if let Ok(mut i) = inner.try_borrow_mut() {
                    i.tick();
                }
            });
        }
        inner.borrow_mut().sync_all();
        EditorController {
            inner,
            _timer: timer,
        }
    }

    /// Closure handles for other controllers.
    pub(crate) fn add_media_handle(&self) -> Rc<dyn Fn(Vec<MediaId>)> {
        let inner = Rc::clone(&self.inner);
        Rc::new(move |ids| run_or_defer(&inner, move |i| i.add_media(&ids)))
    }

    /// Library "Add as collage".
    pub(crate) fn add_as_collage_handle(&self) -> Rc<dyn Fn(Vec<MediaId>)> {
        let inner = Rc::clone(&self.inner);
        Rc::new(move |ids| run_or_defer(&inner, move |i| i.add_as_collage(&ids)))
    }

    /// Library "Add to collage" (no point) and drops on the inspector's
    /// collage canvas (a point as fractions of the canvas).
    pub(crate) fn add_to_collage_handle(&self) -> crate::library_ui::CollageDropHook {
        let inner = Rc::clone(&self.inner);
        Rc::new(move |ids, at| run_or_defer(&inner, move |i| i.add_to_selected_collage(&ids, at)))
    }

    /// The open project's frame shape, for the library's crop area window.
    pub(crate) fn frame_aspect_handle(&self) -> Rc<dyn Fn() -> clipforge_core::Aspect> {
        let inner = Rc::clone(&self.inner);
        Rc::new(move || {
            inner
                .try_borrow()
                .map_or(clipforge_core::Aspect::default(), |i| {
                    i.project.settings.aspect
                })
        })
    }

    /// Library "Show in timeline": select the clips using the items.
    pub(crate) fn show_in_timeline_handle(&self) -> Rc<dyn Fn(Vec<MediaId>)> {
        let inner = Rc::clone(&self.inner);
        Rc::new(move |ids| run_or_defer(&inner, move |i| i.show_in_timeline(&ids)))
    }

    /// The library prepares its picture menu items for a picture.
    pub(crate) fn connect_picture_menu(&self, hook: Rc<dyn Fn(MediaId)>) {
        self.inner.borrow_mut().picture_menu = Some(hook);
    }

    /// The library opens its crop area window for a photo (#26).
    pub(crate) fn connect_open_crop(&self, hook: Rc<dyn Fn(MediaId)>) {
        self.inner.borrow_mut().open_crop = Some(hook);
    }

    /// The library opens its remove objects window for a photo (#28).
    pub(crate) fn connect_open_retouch(&self, hook: Rc<dyn Fn(MediaId)>) {
        self.inner.borrow_mut().open_retouch = Some(hook);
    }

    /// The library learns which photos got their crop area back (#26).
    pub(crate) fn connect_fixes_restored(&self, hook: Rc<dyn Fn(Vec<MediaId>)>) {
        self.inner.borrow_mut().fixes_restored = Some(hook);
    }

    /// Library drag over the collage canvas (highlight on / off).
    pub(crate) fn collage_hover_handle(&self) -> Rc<dyn Fn(bool)> {
        let inner = Rc::clone(&self.inner);
        Rc::new(move |over| run_or_defer(&inner, move |i| i.collage_drop_hover(over)))
    }

    /// Drag hover from the library: `Some((x, y))` (x in strip content
    /// pixels, y from the strip's top) shows the drop marker, `None` hides it.
    pub(crate) fn drop_hover_handle(&self) -> crate::library_ui::DropHoverHook {
        let inner = Rc::clone(&self.inner);
        Rc::new(move |x| run_or_defer(&inner, move |i| i.library_drop_hover(x)))
    }

    /// Drop from the library at strip content x and strip-local y.
    pub(crate) fn drop_insert_handle(&self) -> Rc<dyn Fn(Vec<MediaId>, f32, f32)> {
        let inner = Rc::clone(&self.inner);
        Rc::new(move |ids, x, y| run_or_defer(&inner, move |i| i.insert_media_at_x(&ids, x, y)))
    }

    /// The library fixed items (capture date, rotation): clips of the open
    /// project follow, as one undo step.
    pub(crate) fn media_fixed_handle(&self) -> Rc<dyn Fn(Vec<clipforge_core::MediaRef>)> {
        let inner = Rc::clone(&self.inner);
        Rc::new(move |refs| run_or_defer(&inner, move |i| i.media_fixed(refs)))
    }

    /// The library updated items (relinked, missing or found again): the
    /// open project follows their paths (#43), without an undo step.
    pub(crate) fn library_updated_handle(&self) -> Rc<dyn Fn(Vec<MediaId>)> {
        let inner = Rc::clone(&self.inner);
        Rc::new(move |ids| run_or_defer(&inner, move |i| i.library_updated(&ids)))
    }

    /// The projects folder, shared with the project browser.
    pub(crate) fn store(&self) -> Rc<crate::projects::ProjectStore> {
        Rc::clone(&self.inner.borrow().store)
    }

    /// Whether the browser should show at startup (nothing to reopen).
    pub(crate) fn wants_browser_at_start(&self) -> bool {
        self.inner.borrow().startup_browser
    }

    /// Connects the project browser.
    pub(crate) fn connect_browser(&self, show: Rc<dyn Fn()>) {
        self.inner.borrow_mut().show_browser = Some(show);
    }

    /// Browser actions on the editor.
    pub(crate) fn project_handles(&self) -> ProjectHandles {
        let open = Rc::clone(&self.inner);
        let new = Rc::clone(&self.inner);
        let current = Rc::clone(&self.inner);
        let forget = Rc::clone(&self.inner);
        let retitle = Rc::clone(&self.inner);
        ProjectHandles {
            retitle: Rc::new(move |title| {
                run_or_defer(&retitle, move |i| {
                    let event_date_ms = i.project.event_date_ms;
                    i.apply(Command::SetProjectInfo {
                        title,
                        event_date_ms,
                    });
                    i.save_managed();
                });
            }),
            open: Rc::new(move |path| run_or_defer(&open, move |i| i.open_project_path(path))),
            new: Rc::new(move || run_or_defer(&new, Inner::new_project)),
            current: Rc::new(move || {
                current
                    .try_borrow()
                    .ok()
                    .and_then(|i| i.project_path.clone())
            }),
            flush: {
                let inner = Rc::clone(&self.inner);
                Rc::new(move || {
                    if let Ok(mut i) = inner.try_borrow_mut() {
                        i.save_managed();
                    }
                })
            },
            deleted: Rc::new(move |path| {
                run_or_defer(&forget, move |i| {
                    if i.project_path.as_deref() == Some(path.as_path()) {
                        i.discard_project();
                    }
                });
            }),
        }
    }

    /// Where to report the media the project uses.
    pub(crate) fn connect_used(&self, hook: Rc<dyn Fn(std::collections::HashSet<MediaId>)>) {
        let mut i = self.inner.borrow_mut();
        i.used_hook = Some(hook);
        i.report_used();
    }

    /// Initial snapping state from the settings file (does not call the hook).
    pub(crate) fn init_snapping(&self, on: bool) {
        let mut i = self.inner.borrow_mut();
        i.snapping = on;
        if let Some(w) = i.state() {
            w.global::<EditorState>().set_snapping(on);
        }
    }

    /// Called with the new state whenever the user changes snapping.
    pub(crate) fn connect_snapping_changed(&self, hook: Rc<dyn Fn(bool)>) {
        self.inner.borrow_mut().snapping_hook = Some(hook);
    }

    pub(crate) fn preview_thumb_handle(&self) -> Rc<dyn Fn(MediaId, Option<PathBuf>)> {
        let inner = Rc::clone(&self.inner);
        Rc::new(move |id, path| run_or_defer(&inner, move |i| i.preview_thumb(id, path)))
    }

    /// Opens the project at `path` (command line, "Open with").
    pub(crate) fn open_path(&self, path: PathBuf) {
        self.inner.borrow_mut().open_project_path(path);
    }

    /// Saves the autosave file now (app exit).
    pub(crate) fn flush_autosave(&self) {
        self.inner.borrow_mut().autosave();
    }

    /// "Generate music" (#18): the key store (OS keychain), the model chosen
    /// last time and where to remember a new choice.
    pub(crate) fn connect_music_generation(
        &self,
        keys: Arc<dyn clipforge_platform::SecretStore>,
        model_id: &str,
        on_model: Rc<dyn Fn(String)>,
    ) {
        let mut i = self.inner.borrow_mut();
        i.music_gen.connect(keys, model_id, on_model);
        i.sweep_generated();
        i.sweep_cleaned();
    }

    /// Settings > Music generation: the window to show the key state in,
    /// and a handle that reads, saves or removes the key on a job thread.
    pub(crate) fn connect_key_settings(
        &self,
        settings: slint::Weak<crate::ui::SettingsWindow>,
    ) -> Rc<dyn Fn(generate::KeyOp)> {
        self.inner.borrow_mut().music_gen.connect_settings(settings);
        let inner = Rc::clone(&self.inner);
        Rc::new(move |op| run_or_defer(&inner, move |i| i.key_job(op)))
    }

    /// Quitting: stop a running generation, drop an unadded result.
    pub(crate) fn shutdown_music_generation(&self) {
        self.inner.borrow_mut().generate_shutdown();
    }
}

/// What the project browser can do to the editor.
pub(crate) struct ProjectHandles {
    pub open: Rc<dyn Fn(PathBuf)>,
    pub new: Rc<dyn Fn()>,
    /// The open project's file, if it has one.
    pub current: Rc<dyn Fn() -> Option<PathBuf>>,
    /// Saves the open project now (before the browser reads the folder).
    pub flush: Rc<dyn Fn()>,
    /// A project file was deleted in the browser.
    pub deleted: Rc<dyn Fn(PathBuf)>,
    /// Renames the open project (undoable in the editor).
    pub retitle: Rc<dyn Fn(String)>,
}

impl Inner {
    fn state(&self) -> Option<MainWindow> {
        self.window.upgrade()
    }

    // ----- commands -------------------------------------------------------

    fn apply(&mut self, command: Command) {
        // Texts moved in time anchor to what they sit on now.
        let command = crate::text_view::reanchor_moved(&self.project.texts, command);
        // Text commands also close the lanes they leave empty, in the same
        // undo step (the one place for this: undo and redo replay inverses).
        let command = crate::text_view::compact_after(&self.project, command);
        let music = self.project.music.clone();
        match self.history.apply(&mut self.project, command) {
            Ok(()) => {
                self.music_changed_from(&music);
                self.selection.retain_existing(&self.project.clips);
                self.retain_text_selection();
                self.retain_song_selection();
                self.dirty_since.get_or_insert_with(Instant::now);
                self.sync_all();
            }
            Err(e) => warn!(error = %e, "command rejected"),
        }
    }

    /// Playback mixes a copy of the project: changed music (fades, volume,
    /// moved songs) starts it again at the playhead, so it is heard at once.
    fn music_changed_from(&self, before: &clipforge_core::Music) {
        if self.playing && self.project.music != *before {
            self.preview.player.play_audio(&self.project, self.playhead);
        }
    }

    /// Indices a bulk edit applies to: the selection, or every clip.
    fn targets(&self) -> Vec<usize> {
        self.selection.indices(&self.project.clips)
    }

    /// Library fixes for media of the open project: refreshed references
    /// (one undo step) and fresh strip thumbnails.
    fn media_fixed(&mut self, refs: Vec<clipforge_core::MediaRef>) {
        let refs: Vec<clipforge_core::MediaRef> = refs
            .into_iter()
            .filter_map(|mut r| {
                let old = self.project.media.get(&r.id)?;
                // Keep what the project knows best about its own copy.
                r.path.clone_from(&old.path);
                (r != *old).then_some(r)
            })
            .collect();
        for r in &refs {
            // Only a new library turn changes the stored thumbnail itself; a
            // new crop area is applied by the crop, so the picture is not
            // reloaded (#12 D7).
            if self
                .project
                .media
                .get(&r.id)
                .is_some_and(|old| old.rotate != r.rotate)
            {
                self.strip_thumbs.remove(&r.id);
            }
            // A new or cleared cleaned copy changes the picture itself: the
            // library made new thumbnails, so drop the old still and strip
            // thumbnail (#36).
            if self
                .project
                .media
                .get(&r.id)
                .is_some_and(|old| old.cleaned != r.cleaned)
            {
                self.strip_thumbs.remove(&r.id);
                self.preview.stills.remove(&self.scheduler, r.id);
            }
        }
        if !refs.is_empty() {
            self.apply(Command::UpdateMedia { refs });
            self.preview_dirty = true;
        }
    }

    /// Selects every clip that shows one of `ids` (collage cells too),
    /// moves the playhead to the first and scrolls it into view.
    fn show_in_timeline(&mut self, ids: &[MediaId]) {
        let hits = editor_view::clips_using(&self.project.clips, ids);
        let Some(&first) = hits.first() else {
            return;
        };
        self.leave_music();
        self.leave_texts();
        self.selection.clear();
        self.selection
            .ids
            .extend(hits.iter().map(|&i| self.project.clips[i].id));
        self.selection.anchor = Some(self.project.clips[first].id);
        self.selection.focus = Some(self.project.clips[first].id);
        if let Some(p) = clipforge_core::timeline::placements(&self.project.clips).get(first) {
            self.playhead = p.start;
        }
        self.preview_dirty = true;
        self.sync_timeline();
        self.reveal_focused_clip();
    }

    /// Tells the library which media the project uses.
    fn report_used(&self) {
        let Some(hook) = self.used_hook.clone() else {
            return;
        };
        let used: std::collections::HashSet<MediaId> = self
            .project
            .clips
            .iter()
            .flat_map(clipforge_core::Clip::media_ids)
            .chain(self.project.music.songs.iter().map(|s| s.media))
            .collect();
        hook(used);
    }

    fn add_media(&mut self, ids: &[MediaId]) {
        let at = self.project.clips.len();
        self.insert_media(ids, at);
    }

    fn insert_media_at_x(&mut self, ids: &[MediaId], x: f32, y: f32) {
        let boxes = layout(&self.project.clips, self.pps);
        let at = editor_view::drop_index(&boxes, x);
        // Songs dropped on the music lane start where they were dropped.
        let song_at = self.on_music_lane(y).then(|| self.drop_time(x));
        self.insert_media_with(ids, at, song_at);
        self.library_drop_hover(None);
    }

    /// Whether strip-local `y` is on the music lane.
    fn on_music_lane(&self, y: f32) -> bool {
        self.state().is_some_and(|w| {
            let r = w.get_editor_strip_rect();
            crate::song_view::music_lane_at_y(y, r.music_top, r.music_height)
        })
    }

    /// Timeline time of a drop at strip x, in whole frames.
    fn drop_time(&self, x: f32) -> Ticks {
        editor_view::whole_frames(
            crate::song_view::time_at_strip_x(x, self.pps),
            self.project.settings.frame_rate,
        )
    }

    fn library_drop_hover(&self, at: Option<(f32, f32)>) {
        let Some(w) = self.state() else { return };
        let s = w.global::<EditorState>();
        let music_x = at
            .filter(|(_, y)| self.on_music_lane(*y))
            .map_or(-1.0, |(x, _)| {
                let t = self.drop_time(x);
                editor_view::x_at_time(
                    &self.project.clips,
                    &layout(&self.project.clips, self.pps),
                    t,
                )
            });
        s.set_music_drop_x(music_x);
        match at.map(|(x, _)| x) {
            Some(x) => {
                let boxes = layout(&self.project.clips, self.pps);
                let to = editor_view::drop_index(&boxes, x);
                let marker_x = if to < boxes.len() {
                    boxes[to].x
                } else {
                    editor_view::strip_width(&boxes)
                };
                s.set_drop_marker(i32::try_from(to).unwrap_or(-1));
                s.set_drop_marker_x(marker_x);
            }
            None => s.set_drop_marker(-1),
        }
    }

    fn insert_media(&mut self, ids: &[MediaId], at: usize) {
        self.insert_media_with(ids, at, None);
    }

    /// Photos and videos go in at clip index `at`; songs at `song_at` (a
    /// drop on the music lane) or after the last song.
    fn insert_media_with(&mut self, ids: &[MediaId], at: usize, song_at: Option<Ticks>) {
        let at = at.min(self.project.clips.len());
        let mut refs = Vec::new();
        let (mut skipped, mut in_cloud) = (0usize, 0usize);
        {
            let cat = self.library.catalogue();
            for id in ids {
                let record = cat.get(*id).ok();
                match record.as_ref().and_then(media_ref_for) {
                    Some(r) => refs.push(r),
                    None if record.as_ref().is_some_and(|r| {
                        r.cloud_state == clipforge_library::CloudState::Placeholder
                    }) =>
                    {
                        in_cloud += 1;
                    }
                    None => skipped += 1,
                }
            }
        }
        if refs.is_empty() {
            match (in_cloud, skipped) {
                (0, 0) => self.set_status(0, 0),
                (0, n) => self.set_status(2, n),
                (n, _) => self.set_status(5, n),
            }
            return;
        }
        let added = refs.len();
        // Audio goes to the music; photos and videos become clips. One undo step.
        let (refs, songs) = editor_view::split_songs(refs);
        let mut commands = Vec::new();
        if !refs.is_empty() {
            let clips = clips_for(&self.project, &refs);
            let entries = clips
                .into_iter()
                .enumerate()
                .map(|(k, c)| (at + k, c))
                .collect();
            commands.push(Command::InsertClips {
                entries,
                media: refs,
            });
        }
        commands.extend(self.songs_command_at(songs, song_at));
        self.apply(Command::Batch { commands });
        self.set_status(
            if skipped > 0 { 2 } else { 1 },
            if skipped > 0 { skipped } else { added },
        );
        if self.playhead >= total_duration(&self.project.clips) {
            self.playhead = Ticks::ZERO;
        }
        self.preview_dirty = true;
    }

    /// Status kinds: 0 none, 1 added N, 2 skipped N, 3 shuffled transitions
    /// on N clips, 4 shuffled motion on N photos.
    fn set_status(&mut self, kind: u8, n: usize) {
        self.status_since = (kind != 0).then(Instant::now);
        if let Some(w) = self.state() {
            let strings = w.global::<crate::ui::Strings>();
            strings.set_count(i32::try_from(n).unwrap_or(i32::MAX));
            let text = match kind {
                1 => strings.get_added_clips(),
                2 => strings.get_skipped_items(),
                4 => strings.get_shuffled_motion(),
                5 => strings.get_skipped_cloud(),
                _ => SharedString::default(),
            };
            w.global::<EditorState>().set_status_text(text);
        }
    }

    fn select_all(&mut self) {
        self.leave_music();
        self.leave_texts();
        self.selection.select_all(&self.project.clips);
        self.sync_timeline();
    }

    /// Escape: drop the selection (DESIGN.md §3 selection model).
    fn clear_selection(&mut self) {
        // Escape first cancels a gesture in progress (DESIGN.md §5).
        if self.cancel_trim()
            || self.cancel_transition_drag()
            || self.cancel_shift()
            || self.cancel_text_drag()
            || self.cancel_song_drag()
        {
            return;
        }
        if self.editing_text.is_some() {
            self.end_inline_edit();
            self.sync_all();
            return;
        }
        self.leave_music();
        self.leave_texts();
        self.selection.clear();
        self.preview_dirty = true;
        self.sync_all();
    }

    // ----- keyboard navigation (docs/ux/decisions/keyboard-navigation.md) --

    /// Where focus goes when the strip is entered: the focused clip, else
    /// the first selected one, else the clip under the playhead.
    fn entry_clip(&self) -> Option<usize> {
        let clips = &self.project.clips;
        if clips.is_empty() {
            return None;
        }
        self.selection
            .focus_index(clips)
            .or_else(|| self.selection.indices(clips).first().copied())
            .or_else(|| {
                clipforge_core::timeline::placements(clips)
                    .iter()
                    .rposition(|p| p.start <= self.playhead)
            })
            .or(Some(0))
    }

    /// ↑/↓: previous/next clip. The playhead jumps to its start (edit point).
    fn clip_navigate(&mut self, forward: bool, mode: i32) {
        let len = self.project.clips.len();
        let target = match self.selection.focus_index(&self.project.clips) {
            Some(from) => clip_nav(Some(from), len, forward),
            // The first key press only lands on the entry clip.
            None => self.entry_clip(),
        };
        let Some(target) = target else { return };
        match mode {
            1 => self
                .selection
                .click(&self.project.clips, target, true, false),
            2 => self.selection.set_focus(&self.project.clips, target),
            _ => self
                .selection
                .click(&self.project.clips, target, false, false),
        }
        if let Some(p) = clipforge_core::timeline::placements(&self.project.clips).get(target) {
            self.playhead = p.start;
            self.preview_dirty = true;
        }
        self.sync_timeline();
        self.reveal_focused_clip();
    }

    /// Enter: flip the focused clip in or out of the selection.
    fn toggle_focused_clip(&mut self) {
        if self.selection.focus_index(&self.project.clips).is_none()
            && let Some(i) = self.entry_clip()
        {
            self.selection.set_focus(&self.project.clips, i);
        }
        self.selection.toggle_focused(&self.project.clips);
        self.sync_timeline();
        self.reveal_focused_clip();
    }

    /// Alt/Option+←/→: move the selection (or the focused clip) one place.
    fn nudge_clips(&mut self, later: bool) {
        let clips = &self.project.clips;
        let mut indices = self.selection.indices(clips);
        if indices.is_empty()
            && let Some(f) = self.selection.focus_index(clips)
        {
            indices.push(f);
        }
        let dir = if later { Nudge::Later } else { Nudge::Earlier };
        let Some(to) = nudge_target(clips.len(), &indices, dir) else {
            return;
        };
        if self.selection.focus_index(clips).is_none()
            && let Some(first) = indices.first()
        {
            self.selection.set_focus(clips, *first);
        }
        if let Some(cmd) = Command::move_clips(clips.len(), &indices, to) {
            self.apply(cmd);
            self.preview_dirty = true;
            self.reveal_focused_clip();
        }
    }

    fn strip_focus_entered(&mut self) {
        self.set_preview_focused(false);
        if self.selection.focus_index(&self.project.clips).is_none()
            && let Some(i) = self.entry_clip()
        {
            self.selection.set_focus(&self.project.clips, i);
        }
        self.sync_timeline();
        self.reveal_focused_clip();
    }

    /// Publishes the focused clip's box so the strip scrolls it into view.
    fn reveal_focused_clip(&self) {
        let Some(i) = self.selection.focus_index(&self.project.clips) else {
            return;
        };
        let boxes = layout(&self.project.clips, self.pps);
        let (Some(b), Some(w)) = (boxes.get(i), self.state()) else {
            return;
        };
        let s = w.global::<EditorState>();
        s.set_focus_clip_x(b.x);
        s.set_focus_clip_width(b.width);
        s.set_focus_token(s.get_focus_token().wrapping_add(1));
    }

    /// Right-click on the clip track: an unselected clip becomes the
    /// selection (NN/G contextual menus); the menu learns what applies.
    fn clip_context(&mut self, index: i32) {
        self.menu_cell = None;
        if let Some(w) = self.state() {
            w.global::<EditorState>().set_menu_cell(-1);
        }
        self.leave_music();
        self.leave_texts();
        let target = usize::try_from(index)
            .ok()
            .filter(|i| *i < self.project.clips.len());
        if let Some(i) = target {
            let id = self.project.clips[i].id;
            if !self.selection.ids.contains(&id) {
                self.selection.click(&self.project.clips, i, false, false);
            }
        }
        let indices = self.selection.indices(&self.project.clips);
        let can_remove_gaps = editor_view::has_gaps_between(&self.project.clips, &indices);
        let (single_media, can_focus) = self.menu_clip_crop(index);
        if let Some(w) = self.state() {
            let s = w.global::<EditorState>();
            s.set_menu_clip_index(index);
            s.set_menu_clip_single_media(single_media);
            s.set_menu_clip_can_crop(can_focus);
            s.set_menu_can_remove_gaps(can_remove_gaps);
        }
        self.sync_timeline();
    }

    /// Context menu "Remove gaps": the selected clips attach again (with the
    /// overlap their transitions need); later clips move up. One undo step.
    fn remove_gaps(&mut self) {
        let indices = self.selection.indices(&self.project.clips);
        let entries = editor_view::close_gaps(&self.project.clips, &indices);
        if entries.is_empty() {
            return;
        }
        self.apply(Command::SetOffsets { entries });
        self.preview_dirty = true;
    }

    /// Cmd/Ctrl+D: copies of the selected clips after the last of them, the
    /// copies selected; one undo step.
    fn duplicate_selected(&mut self) {
        let indices = self.selection.indices(&self.project.clips);
        let entries = editor_view::duplicate_entries(&self.project.clips, &indices);
        if entries.is_empty() {
            return;
        }
        let copies: Vec<_> = entries.iter().map(|(_, c)| c.id).collect();
        self.apply(Command::InsertClips {
            entries,
            media: Vec::new(),
        });
        self.selection.clear();
        self.selection.ids.extend(copies.iter().copied());
        self.selection.anchor = copies.first().copied();
        self.selection.focus = copies.first().copied();
        self.preview_dirty = true;
        self.sync_timeline();
    }

    /// Ctrl/Cmd+C: the selected clips (and their media) to the clipboard.
    /// Returns whether anything was copied.
    fn copy_clips(&mut self) -> bool {
        let indices = self.targets();
        if indices.is_empty() {
            return false;
        }
        self.clipboard = indices
            .iter()
            .map(|&i| self.project.clips[i].clone())
            .collect();
        self.clipboard_media = self
            .clipboard
            .iter()
            .flat_map(clipforge_core::Clip::media_ids)
            .filter_map(|id| self.project.media.get(&id).cloned())
            .collect();
        if let Some(w) = self.state() {
            w.global::<EditorState>().set_can_paste_clips(true);
        }
        true
    }

    /// Ctrl/Cmd+X: copy, then remove (one undo step).
    fn cut_clips(&mut self) {
        if self.copy_clips() {
            self.delete_selected();
        }
    }

    /// Ctrl/Cmd+V: copies of the clipboard after the selection (or the clip
    /// under the playhead), selected; one undo step.
    fn paste_clips(&mut self) {
        if self.clipboard.is_empty() {
            return;
        }
        let at = editor_view::paste_index(&self.project.clips, &self.targets(), self.playhead);
        let clips: Vec<clipforge_core::Clip> = self
            .clipboard
            .iter()
            .enumerate()
            .map(|(k, c)| {
                let mut c = c.duplicate();
                if k == 0 {
                    c.offset = None;
                }
                c
            })
            .collect();
        let ids: Vec<_> = clips.iter().map(|c| c.id).collect();
        self.apply(Command::InsertClips {
            entries: clips
                .into_iter()
                .enumerate()
                .map(|(k, c)| (at + k, c))
                .collect(),
            media: self.clipboard_media.clone(),
        });
        self.selection.clear();
        self.selection.ids.extend(ids.iter().copied());
        self.selection.anchor = ids.first().copied();
        self.selection.focus = ids.first().copied();
        self.preview_dirty = true;
        self.sync_timeline();
        self.reveal_focused_clip();
    }

    fn delete_selected(&mut self) {
        if self.remove_selected_songs() {
            return;
        }
        if self.remove_selected_texts() {
            return;
        }
        let indices = self.selection.indices(&self.project.clips);
        if indices.is_empty() {
            return;
        }
        self.selection.clear();
        self.apply(Command::RemoveClips { indices });
        self.preview_dirty = true;
    }

    fn undo(&mut self) {
        let before = self.project.media.clone();
        let music = self.project.music.clone();
        if self.history.undo(&mut self.project).is_some() {
            self.music_changed_from(&music);
            self.write_fixes_back(&before);
            self.follow_library_paths_after(&before);
            self.selection.retain_existing(&self.project.clips);
            self.retain_text_selection();
            self.retain_song_selection();
            self.dirty_since.get_or_insert_with(Instant::now);
            self.preview_dirty = true;
            self.sync_all();
        }
    }

    fn redo(&mut self) {
        let before = self.project.media.clone();
        let music = self.project.music.clone();
        if self.history.redo(&mut self.project).is_some() {
            self.music_changed_from(&music);
            self.write_fixes_back(&before);
            self.follow_library_paths_after(&before);
            self.selection.retain_existing(&self.project.clips);
            self.retain_text_selection();
            self.retain_song_selection();
            self.dirty_since.get_or_insert_with(Instant::now);
            self.preview_dirty = true;
            self.sync_all();
        }
    }

    /// Typed trim points of the one selected video; anything unreadable or
    /// out of the video puts the old values back.
    fn trim_typed(&mut self, start: &str, end: &str) {
        let targets = self.targets();
        let [index] = targets.as_slice() else { return };
        let clip = &self.project.clips[*index];
        let clipforge_core::ClipSource::Video {
            in_point,
            out_point,
        } = clip.source
        else {
            return;
        };
        let (Some(a), Some(b)) = (format::parse_time(start), format::parse_time(end)) else {
            self.sync_inspector();
            return;
        };
        if (a, b) == (in_point, out_point) {
            self.sync_inspector();
            return;
        }
        let natural = self
            .project
            .media
            .get(&clip.media)
            .and_then(|m| m.duration)
            .unwrap_or(out_point);
        let b = b.min(natural);
        if b - a < editor_view::MIN_TRIM {
            self.sync_inspector();
            return;
        }
        self.apply(Command::SetTrim {
            index: *index,
            in_point: a,
            out_point: b,
        });
        self.preview_dirty = true;
    }

    fn set_duration(&mut self, secs: f32) {
        let indices: Vec<usize> = self
            .targets()
            .into_iter()
            .filter(|&i| self.project.clips[i].is_still())
            .collect();
        if indices.is_empty() {
            return;
        }
        let duration = Ticks::from_seconds_f64(f64::from(secs.max(0.1)));
        self.apply(Command::SetPhotoDuration { indices, duration });
        self.preview_dirty = true;
    }

    fn set_fit(&mut self, idx: i32) {
        let fit = if idx == 1 { Fit::Cover } else { Fit::Contain };
        let indices = self.targets();
        if indices.is_empty() {
            return;
        }
        self.apply(Command::SetFit { indices, fit });
        self.preview_dirty = true;
    }

    fn set_transition(&mut self, idx: i32, secs: f32) {
        let kind = TransitionKind::from_index(usize::try_from(idx).unwrap_or(0));
        let transition = Transition {
            kind,
            duration: Ticks::from_seconds_f64(f64::from(secs.max(0.1))),
        };
        let indices = self.targets();
        if indices.is_empty() {
            return;
        }
        self.apply(Command::SetTransition {
            indices,
            transition,
        });
        self.preview_dirty = true;
    }

    /// The transition length slider: every target keeps its own kind.
    fn set_transition_duration(&mut self, secs: f32) {
        let duration = Ticks::from_seconds_f64(f64::from(secs.max(0.1)));
        let entries =
            editor_view::transition_durations(&self.project.clips, &self.targets(), duration);
        if entries.is_empty() {
            return;
        }
        self.apply(Command::SetTransitionEach { entries });
        self.preview_dirty = true;
    }

    fn set_motion(&mut self, idx: i32) {
        let motion = clipforge_core::Motion::from_index(usize::try_from(idx).unwrap_or(0));
        let targets = self.targets();
        let indices = editor_view::photo_targets(&self.project, &targets);
        if indices.is_empty() {
            return;
        }
        self.apply(Command::SetMotion { indices, motion });
        self.preview_dirty = true;
    }

    /// Varied movement on the photo targets. One undo step.
    fn shuffle_motion(&mut self) {
        let targets = self.targets();
        let indices = editor_view::photo_targets(&self.project, &targets);
        if indices.is_empty() {
            return;
        }
        let entries = clipforge_core::shuffle::motions(&indices, shuffle_seed());
        let n = entries.len();
        self.apply(Command::SetMotionEach { entries });
        self.set_status(4, n);
        self.preview_dirty = true;
    }

    fn rotate_selected(&mut self) {
        let indices = self.targets();
        if indices.is_empty() {
            return;
        }
        // Rotate each clip one step further than it is now.
        let commands: Vec<Command> = indices
            .iter()
            .map(|&i| Command::SetRotate {
                indices: vec![i],
                rotate: self.project.clips[i].rotate.next(),
            })
            .collect();
        self.apply(Command::Batch { commands });
        self.preview_dirty = true;
    }

    fn set_aspect(&mut self, idx: i32) {
        let aspect = if idx == 1 {
            Aspect::Portrait9x16
        } else {
            Aspect::Landscape16x9
        };
        if aspect == self.project.settings.aspect {
            return;
        }
        self.apply(Command::SetSettings {
            settings: ProjectSettings {
                aspect,
                ..self.project.settings.clone()
            },
        });
        self.preview_dirty = true;
    }

    fn set_muted(&mut self, muted: bool) {
        let indices: Vec<usize> = self
            .targets()
            .into_iter()
            .filter(|&i| !self.project.clips[i].is_photo())
            .collect();
        if indices.is_empty() {
            return;
        }
        self.apply(Command::SetMuted { indices, muted });
    }

    fn set_volume(&mut self, percent: f32) {
        let indices: Vec<usize> = self
            .targets()
            .into_iter()
            .filter(|&i| !self.project.clips[i].is_photo())
            .collect();
        if indices.is_empty() {
            return;
        }
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let percent = percent
            .round()
            .clamp(0.0, f32::from(clipforge_core::project::MAX_VOLUME_PERCENT))
            as u16;
        self.apply(Command::SetVolume { indices, percent });
    }

    fn step_frames(&mut self, n: i32) {
        self.set_playing(false);
        let fd = self.project.settings.frame_rate.frame_duration();
        let total = total_duration(&self.project.clips);
        self.playhead = (self.playhead + fd * i64::from(n)).clamp(Ticks::ZERO, total);
        self.preview_dirty = true;
        self.sync_transport();
    }

    fn step_seconds(&mut self, secs: f32) {
        self.set_playing(false);
        let total = total_duration(&self.project.clips);
        self.playhead =
            (self.playhead + Ticks::from_seconds_f64(f64::from(secs))).clamp(Ticks::ZERO, total);
        self.preview_dirty = true;
        self.sync_transport();
    }

    fn set_playing(&mut self, playing: bool) {
        if playing == self.playing {
            return;
        }
        if playing {
            if self.project.clips.is_empty() {
                return;
            }
            if self.playhead >= total_duration(&self.project.clips) {
                self.playhead = Ticks::ZERO;
            }
            self.set_transform_mode(false);
            self.playing = true;
            self.last_tick = Instant::now();
            self.preview_replaced();
            self.preview.player.play_audio(&self.project, self.playhead);
        } else {
            self.playing = false;
            self.preview.player.stop_audio();
        }
        self.sync_transport();
    }

    // ----- transport --------------------------------------------------------

    /// A press or drag on the ruler or empty strip space: the playhead goes
    /// there, onto a clip edge close by when snapping is on.
    fn scrub(&mut self, x: f32, invert_snap: bool) {
        let boxes = layout(&self.project.clips, self.pps);
        let raw = editor_view::time_at_x(&self.project.clips, &boxes, x);
        let edge = crate::text_view::snap_dt(
            &[Ticks::ZERO],
            raw,
            &crate::text_view::clip_edges(&self.project.clips),
            self.pps,
            self.project.settings.frame_rate,
            self.snapping != invert_snap,
        )
        .edge;
        self.move_playhead(edge.unwrap_or(raw));
    }

    /// Playhead to strip x exactly (Home, End).
    fn seek(&mut self, x: f32) {
        let boxes = layout(&self.project.clips, self.pps);
        self.move_playhead(editor_view::time_at_x(&self.project.clips, &boxes, x));
    }

    fn move_playhead(&mut self, t: Ticks) {
        if self.music_selected() || !self.text_selection.is_empty() {
            // A click on empty strip space leaves the music and the texts.
            self.leave_music();
            self.leave_texts();
            self.sync_all();
        }
        self.playhead = t;
        self.set_playing(false);
        self.preview_dirty = true;
        self.sync_transport();
    }

    fn toggle_play(&mut self) {
        let next = !self.playing;
        self.set_playing(next);
    }

    fn tick(&mut self) {
        let now = Instant::now();
        self.gallery_tick(now);
        if self.pick_up_sharpness() | self.pick_up_missing() {
            self.sync_timeline();
        }
        if self.playing {
            let elapsed = now - self.last_tick;
            self.last_tick = now;
            self.playhead += Ticks::from_seconds_f64(elapsed.as_secs_f64());
            let total = total_duration(&self.project.clips);
            if self.playhead >= total {
                self.playhead = total;
                self.set_playing(false);
            }
            // Re-render only when the playhead reaches a new project frame;
            // rendering at 60 Hz for a 30 fps timeline doubles the work.
            let frame_index = self.playhead.to_frames(self.project.settings.frame_rate);
            if frame_index != self.last_played_frame {
                self.last_played_frame = frame_index;
                self.preview_dirty = true;
            }
            self.sync_transport();
        }
        if self.preview.player.take_changed() {
            self.preview_dirty = true;
        }
        if self
            .status_since
            .is_some_and(|t| now.duration_since(t) >= STATUS_VISIBLE)
        {
            self.status_since = None;
            if let Some(w) = self.state() {
                w.global::<EditorState>()
                    .set_status_text(SharedString::default());
            }
        }
        if let Some(rendered) = self.worker.take_frame() {
            self.request_stills(&rendered.missing, Priority::Interactive);
            if self.show_rendered(&rendered.missing)
                && let Some(w) = self.state()
            {
                w.global::<EditorState>()
                    .set_preview(frame_to_image(&rendered.frame));
                self.preview_shown = true;
            }
        }
        self.pick_up_loaded_stills();
        if now.duration_since(self.last_prune) > Duration::from_secs(2) {
            self.last_prune = now;
            self.preview.player.prune();
        }
        // Videos whose decoder kept failing: say which, show the placeholder.
        for id in self.preview.player.take_broken() {
            let name = self
                .project
                .media_ref(id)
                .map_or_else(String::new, |m| m.name.clone());
            self.preview_dirty = true;
            self.status_since = Some(now);
            if let Some(w) = self.state() {
                let strings = w.global::<crate::ui::Strings>();
                strings.set_name(name.into());
                w.global::<EditorState>()
                    .set_status_text(strings.get_video_broken());
            }
        }
        if self.preview_dirty && now - self.last_preview >= PREVIEW_MIN_INTERVAL {
            self.render_preview();
        }
        if let Some(since) = self.dirty_since
            && now - since >= AUTOSAVE_DELAY
        {
            self.autosave();
        }
        self.poll_export();
        self.poll_export_check();
        self.poll_pending_songs(false);
        self.poll_generate();
    }

    // ----- preview ----------------------------------------------------------

    /// The time the monitor shows: at the very end of the show, where no
    /// clip plays any more, the last frame.
    fn shown_time(&self) -> Ticks {
        let total = total_duration(&self.project.clips);
        if self.playhead < total {
            return self.playhead;
        }
        let frame = self.project.settings.frame_rate.frame_duration();
        (total - frame).max(Ticks::ZERO)
    }

    /// Hands the current playhead to the worker thread. The finished frame
    /// is picked up in `tick`.
    fn render_preview(&mut self) {
        self.preview_dirty = false;
        self.last_preview = Instant::now();
        self.worker
            .request(Arc::clone(&self.snapshot), self.shown_time());
        if !self.playing {
            self.prefetch_neighbours();
        }
    }

    // ----- sync to Slint ----------------------------------------------------

    fn sync_all(&mut self) {
        self.drop_transform_mode_without_target();
        self.snapshot = Arc::new(self.preview_project());
        for m in self.project.media.values() {
            if m.kind == clipforge_core::RefKind::Video {
                self.preview.register_video(m.id, &m.path);
            }
        }
        self.sync_timeline();
        self.sync_transport();
        self.sync_inspector();
        self.sync_project();
        self.report_used();
        self.check_missing(false);
    }

    fn sync_timeline(&mut self) {
        self.drop_transform_mode_without_target();
        let out = self.project.reference_frame();
        self.score_timeline(out, Priority::Background);
        let boxes = self.display_boxes();
        let clips = self.display_clips().into_owned();
        let overlays = self.display_overlays(&clips, &boxes);
        let thumbs: Vec<Option<slint::Image>> = clips
            .iter()
            .map(|c| {
                (!c.is_title() && !c.is_collage())
                    .then(|| self.strip_thumb(c.media))
                    .flatten()
            })
            .collect();
        let cells: Vec<Vec<crate::ui::CollageCellView>> = clips
            .iter()
            .zip(&boxes)
            .map(|(c, b)| {
                c.as_collage()
                    .map(|col| self.collage_cells(col, collage::CellShape::Card { width: b.width }))
                    .unwrap_or_default()
            })
            .collect();
        // Cropped cheaply on every sync (crop area, framing, rotation and zoom
        // change it without a new thumbnail).
        let crops: Vec<crate::ui::ThumbCrop> = clips
            .iter()
            .zip(&boxes)
            .zip(&thumbs)
            .map(|((c, b), thumb)| {
                let Some(img) = thumb else {
                    return Default::default();
                };
                let size = img.size();
                let t = editor_view::clip_card_crop(
                    &self.project,
                    c,
                    (size.width, size.height),
                    b.width,
                );
                crate::ui::ThumbCrop {
                    x: t.x,
                    y: t.y,
                    width: t.width,
                    height: t.height,
                    clip_x: t.clip_x,
                    clip_y: t.clip_y,
                    clip_width: t.clip_width,
                    clip_height: t.clip_height,
                    angle: t.angle,
                }
            })
            .collect();
        let mut rows = Vec::with_capacity(clips.len());
        for (i, ((((clip, b), thumb), cells), crop)) in clips
            .iter()
            .zip(&boxes)
            .zip(thumbs)
            .zip(cells)
            .zip(crops)
            .enumerate()
        {
            let missing = self.missing_path(&clip.media_ids()).map(path_text);
            let sharp = crate::library_view::sharpness_cell(match self.clip_state(clip, out) {
                sharpness::ClipSharpness::Score(s) => Some(s),
                _ => None,
            });
            rows.push(TimelineClip {
                index: i32::try_from(i).unwrap_or(0),
                id: SharedString::from(clip.id.to_string()),
                title: SharedString::from(
                    self.project
                        .media
                        .get(&clip.media)
                        .map(|m| m.name.clone())
                        .unwrap_or_default(),
                ),
                has_thumb: thumb.is_some(),
                thumb: thumb.unwrap_or_default(),
                x: b.x,
                width: b.width,
                overlap: overlays[i],
                selected: self.selection.ids.contains(&clip.id),
                duration_text: SharedString::from(format::duration(clip.duration())),
                transition: editor_view::clip_flags(clip).transition,
                is_video: clip.is_video(),
                muted: clip.muted,
                moving: editor_view::clip_flags(clip).moving,
                focused: self.selection.focus == Some(clip.id),
                is_title: clip.is_title(),
                title_bg: match clip.source {
                    clipforge_core::ClipSource::Title { background, .. } => {
                        let [r, g, b] = clipforge_render::title_rgb(background);
                        slint::Color::from_rgb_u8(r, g, b)
                    }
                    _ => slint::Color::default(),
                },
                is_collage: clip.is_collage(),
                cells: ModelRc::new(VecModel::from(cells)),
                collage_bg: collage::collage_bg(clip),
                crop,
                sharpness: sharp.0,
                sharpness_score: sharp.1,
                missing: missing.is_some(),
                missing_path: missing.unwrap_or_default(),
            });
        }
        // Reuse the model in place to avoid flicker.
        update_rows(&self.clips_model, rows);
        if let Some(w) = self.state() {
            let s = w.global::<EditorState>();
            s.set_strip_width(editor_view::strip_width(&boxes));
            s.set_selected_count(i32::try_from(self.selection.ids.len()).unwrap_or(0));
            let selected = self.selection.indices(&self.project.clips);
            s.set_can_remove_gaps(editor_view::has_gaps_between(
                &self.project.clips,
                &selected,
            ));
            s.set_clip_count(i32::try_from(self.project.clips.len()).unwrap_or(0));
        }
        self.sync_inspector();
        self.sync_collage();
        self.sync_transport();
        self.sync_music();
        self.sync_texts();
    }

    fn strip_thumb(&mut self, id: MediaId) -> Option<slint::Image> {
        if let Some(img) = self.strip_thumbs.get(&id) {
            return Some(img);
        }
        let path = self
            .library
            .request_thumb(id, ThumbLevel::Small, Priority::Soon)?;
        let img = slint::Image::load_from_path(&path).ok()?;
        let size = img.size();
        let bytes = u64::from(size.width) * u64::from(size.height) * 4;
        self.strip_thumbs.insert(id, img.clone(), bytes);
        Some(img)
    }

    fn sync_transport(&self) {
        let Some(w) = self.state() else { return };
        let s = w.global::<EditorState>();
        let boxes = self.display_boxes();
        s.set_playhead_x(editor_view::x_at_time(
            &self.display_clips(),
            &boxes,
            self.playhead,
        ));
        s.set_time_text(SharedString::from(format::duration(self.playhead)));
        s.set_total_text(SharedString::from(format::duration(total_duration(
            &self.project.clips,
        ))));
        s.set_playing(self.playing);
        self.sync_can_split();
    }

    fn sync_inspector(&self) {
        let Some(w) = self.state() else { return };
        let s = w.global::<EditorState>();
        // One video selected: its trim points as editable times.
        let targets = self.targets();
        let trim = match targets.as_slice() {
            [i] => match self.project.clips[*i].source {
                clipforge_core::ClipSource::Video {
                    in_point,
                    out_point,
                } => Some((in_point, out_point)),
                _ => None,
            },
            _ => None,
        };
        s.set_trim_visible(trim.is_some());
        // Selected clips whose file is missing (#43).
        let gone: Vec<&std::path::Path> = targets
            .iter()
            .flat_map(|&i| self.project.clips[i].media_ids())
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .filter_map(|id| self.missing_path(&[id]))
            .collect();
        s.set_missing_count(i32::try_from(gone.len()).unwrap_or(i32::MAX));
        s.set_missing_path(gone.first().map(|p| path_text(p)).unwrap_or_default());
        if let Some((a, b)) = trim {
            s.set_trim_in_text(format::time_field(a).into());
            s.set_trim_out_text(format::time_field(b).into());
        }
        // Show the first target's values (or the defaults).
        let first = self
            .targets()
            .first()
            .map(|&i| self.project.clips[i].clone());
        let (duration, fit, transition) = match first {
            Some(c) => (c.duration(), c.fit, c.transition_in),
            None => (
                self.project.settings.default_photo_duration,
                self.project.settings.default_fit,
                self.project.settings.default_transition,
            ),
        };
        #[allow(clippy::cast_possible_truncation)]
        s.set_duration_seconds(duration.as_seconds_f64() as f32);
        s.set_fit_index(if fit == Fit::Cover { 1 } else { 0 });
        s.set_transition_index(i32::try_from(transition.kind.index()).unwrap_or(0));
        if transition.kind != TransitionKind::Cut {
            #[allow(clippy::cast_possible_truncation)]
            s.set_transition_seconds(transition.duration.as_seconds_f64() as f32);
        }
        s.set_aspect_index(if self.project.settings.aspect == Aspect::Portrait9x16 {
            1
        } else {
            0
        });
        let targets = self.targets();
        let videos: Vec<&clipforge_core::Clip> = targets
            .iter()
            .map(|&i| &self.project.clips[i])
            .filter(|c| c.is_video())
            .collect();
        s.set_has_video_target(!videos.is_empty());
        s.set_only_video_target(!videos.is_empty() && videos.len() == targets.len());
        let photos = editor_view::photo_targets(&self.project, &targets);
        s.set_has_photo_target(!photos.is_empty() || self.project.clips.is_empty());
        let motion = photos
            .first()
            .map_or(self.project.settings.default_motion, |&i| {
                self.project.clips[i].motion
            });
        s.set_motion_index(i32::try_from(motion.index()).unwrap_or(0));
        s.set_transition_capped(
            transition.kind != TransitionKind::Cut
                && editor_view::transition_capped(&self.project, &targets, transition.duration),
        );
        if let Some(v) = videos.first() {
            s.set_muted(v.muted);
            s.set_volume_percent(f32::from(v.volume_percent));
        }
        self.sync_framing();
        self.sync_title_target();
    }

    fn sync_project(&self) {
        let Some(w) = self.state() else { return };
        let s = w.global::<EditorState>();
        let title = if self.project.name.is_empty() {
            w.global::<crate::ui::Strings>()
                .get_untitled_project()
                .to_string()
        } else {
            self.project.name.clone()
        };
        s.set_project_title(title.into());
        self.sync_project_settings();
        s.set_can_undo(self.history.can_undo());
        s.set_can_redo(self.history.can_redo());
        self.export_refresh();
    }
}

/// A path as the user reads it.
fn path_text(path: &std::path::Path) -> SharedString {
    SharedString::from(path.display().to_string())
}

/// Seed for the shuffle actions: the clock, so every click gives a new mix.
fn shuffle_seed() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| {
            u64::try_from(d.as_nanos() & u128::from(u64::MAX)).unwrap_or(0)
        })
}

fn frame_to_image(frame: &Frame) -> slint::Image {
    let buffer = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(
        &frame.rgba,
        frame.width,
        frame.height,
    );
    slint::Image::from_rgba8(buffer)
}

/// Replaces a model's rows in place: changed rows are set, extra rows are
/// added or removed at the end only, so Slint keeps the elements of the
/// rows that stay, and a gesture on one of them, alive.
pub(crate) fn update_rows<T: Clone + PartialEq + 'static>(model: &VecModel<T>, rows: Vec<T>) {
    let keep = model.row_count().min(rows.len());
    while model.row_count() > rows.len() {
        model.remove(model.row_count() - 1);
    }
    for (i, row) in rows.into_iter().enumerate() {
        if i >= keep {
            model.push(row);
        } else if model.row_data(i).as_ref() != Some(&row) {
            model.set_row_data(i, row);
        }
    }
}
