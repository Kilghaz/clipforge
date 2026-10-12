//! "Generate music" (#18, ADR-0019): the window, the generation job, the
//! preview and Add / Discard. Part of `editor_ui`; works on the same
//! `Inner` state. The decisions behind it are in
//! `docs/ux/decisions/generate-music.md`; the pure parts in `generate_view`.

use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use clipforge_core::timeline::total_duration;
use clipforge_jobs::{CancellationToken, JobError, Priority, Progress};
use clipforge_library::ProbeState;
use clipforge_online::{Client, GenerateError, GenerateRequest};
use clipforge_platform::{MemoryStore, SecretStore};
use slint::{ComponentHandle, Model as _, ModelRc, SharedString, VecModel};
use tracing::{info, warn};

use super::Inner;
use crate::editor_view::media_ref_for;
use crate::format;
use crate::generate_view::{self, AddDecision, Plan, Status, TrackProbe};
use crate::ui::{GenerateMusicWindow, GenerateState, GeneratedTrack, SettingsWindow, Shell};

/// Generated tracks the library has not read after this long are given up.
const ADD_TIMEOUT: Duration = Duration::from_secs(120);
/// Where the user creates an API key (Settings link).
pub(crate) const API_KEYS_URL: &str = "https://elevenlabs.io/app/settings/api-keys";

enum GenEvent {
    Progress(Progress),
    Finished(Result<Vec<PathBuf>, GenerateError>),
}

/// What a keychain job does. All keychain access runs on job threads: on
/// macOS a read can show a permission prompt, which must not freeze the UI.
pub(crate) enum KeyOp {
    Read,
    Save(String),
    Remove,
}

/// The key state after a keychain job.
struct KeyEvent {
    has_key: bool,
    hint: String,
    /// `Some(stored)` after Save / Remove.
    op_ok: Option<bool>,
}

struct Run {
    token: CancellationToken,
    events: crossbeam_channel::Receiver<GenEvent>,
    /// The requested track lengths (the show may change meanwhile).
    lengths_ms: Vec<u64>,
}

/// Everything "Generate music" keeps between ticks.
pub(super) struct MusicGen {
    window: Option<GenerateMusicWindow>,
    visible: bool,
    keys: Arc<dyn SecretStore>,
    client: Client,
    status: Status,
    run: Option<Run>,
    /// Runs cancelled by the user: drained until they end, so files they
    /// finished anyway are deleted.
    cancelled: Vec<Run>,
    /// The finished tracks with their requested lengths, until Add / Discard.
    result: Vec<(PathBuf, u64)>,
    /// Add was chosen: waiting for the library to read these.
    adding_since: Option<Instant>,
    /// The track being previewed.
    playing: Option<usize>,
    /// Called with the chosen model id so `main` can remember it.
    model_hook: Option<Rc<dyn Fn(String)>>,
    last_refresh: Option<Instant>,
    /// Whether a key is stored, as last read by a keychain job.
    has_key: Option<bool>,
    key_events: (
        crossbeam_channel::Sender<KeyEvent>,
        crossbeam_channel::Receiver<KeyEvent>,
    ),
    /// The Settings window, to show the key state there.
    settings: Option<slint::Weak<SettingsWindow>>,
}

impl MusicGen {
    pub(super) fn new() -> MusicGen {
        let window = GenerateMusicWindow::new()
            .inspect_err(|e| warn!(error = %e, "cannot create the generate music window"))
            .ok();
        if let Some(w) = &window {
            w.global::<Shell>().set_macos(cfg!(target_os = "macos"));
            // Until a keychain job says otherwise (no "key needed" flash).
            w.global::<GenerateState>().set_has_key(true);
        }
        MusicGen {
            window,
            visible: false,
            // Replaced by the OS keychain in `main`; tests never touch it.
            keys: Arc::new(MemoryStore::default()),
            client: Client::new(Arc::new(clipforge_online::HttpTransport::new())),
            status: Status::Compose,
            run: None,
            cancelled: Vec::new(),
            result: Vec::new(),
            adding_since: None,
            playing: None,
            model_hook: None,
            last_refresh: None,
            has_key: None,
            key_events: crossbeam_channel::unbounded(),
            settings: None,
        }
    }

    /// The key store, the remembered model and where to save a new choice.
    pub(super) fn connect(
        &mut self,
        keys: Arc<dyn SecretStore>,
        model_id: &str,
        on_model: Rc<dyn Fn(String)>,
    ) {
        self.keys = keys;
        self.model_hook = Some(on_model);
        if let Some(w) = &self.window {
            let index = generate_view::model_index(model_id);
            w.global::<GenerateState>()
                .set_model_index(i32::try_from(index).unwrap_or(0));
        }
    }

    pub(super) fn window(&self) -> Option<&GenerateMusicWindow> {
        self.window.as_ref()
    }

    pub(super) fn connect_settings(&mut self, settings: slint::Weak<SettingsWindow>) {
        self.settings = Some(settings);
    }

    /// Unknown counts as present until a keychain job says otherwise, so
    /// the "key needed" message does not flash on every open.
    fn has_key(&self) -> bool {
        self.has_key.unwrap_or(true)
    }
}

/// Reads the key from `keys`, logging (never showing) errors.
fn read_key(keys: &dyn SecretStore) -> Option<String> {
    keys.get()
        .inspect_err(|e| warn!(error = %e, "cannot read the ElevenLabs key"))
        .ok()
        .flatten()
}

/// Cancelled runs that ended: drop them, deleting any tracks they finished
/// anyway. Runs still going stay.
fn drain_cancelled(runs: &mut Vec<Run>) {
    runs.retain(|run| {
        loop {
            match run.events.try_recv() {
                Ok(GenEvent::Finished(result)) => {
                    if let Ok(paths) = result {
                        clipforge_online::remove_files(&paths);
                    }
                    return false;
                }
                Ok(GenEvent::Progress(_)) => {}
                Err(crossbeam_channel::TryRecvError::Empty) => return true,
                Err(crossbeam_channel::TryRecvError::Disconnected) => return false,
            }
        }
    });
}

/// "Discard": delete the generated files and forget them.
fn discard_files(result: &mut Vec<(PathBuf, u64)>) {
    let paths: Vec<PathBuf> = result.drain(..).map(|(p, _)| p).collect();
    clipforge_online::remove_files(&paths);
}

/// Deletes files in `dir` that `known` does not claim: tracks of a run
/// that crashed or was never added. Subfolders are left alone.
pub(super) fn sweep_unknown(dir: &std::path::Path, known: &dyn Fn(&std::path::Path) -> bool) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let stale: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.is_file() && !known(p))
        .collect();
    if !stale.is_empty() {
        info!(files = stale.len(), "removing unused generated music");
        clipforge_online::remove_files(&stale);
    }
}

impl Inner {
    fn gen_state(&self) -> Option<GenerateState<'_>> {
        self.music_gen
            .window
            .as_ref()
            .map(ComponentHandle::global::<GenerateState>)
    }

    fn set_gen_status(&mut self, status: Status) {
        self.music_gen.status = status;
        if let Some(s) = self.gen_state() {
            s.set_status(status.code());
        }
        self.gen_refresh();
        self.fit_generate_window();
    }

    /// "Generate music…": opens the window, or brings it back.
    pub(super) fn open_generate(&mut self) {
        let first = !self.music_gen.visible;
        if let Some(gw) = &self.music_gen.window {
            if let Err(e) = gw.show() {
                warn!(error = %e, "cannot show the generate music window");
                return;
            }
            self.music_gen.visible = true;
            crate::window_chrome::dark_title_bar(gw.window());
            if let Some(main) = self.state() {
                crate::window_chrome::keep_above_main(gw.window(), main.window());
            }
        }
        self.key_job(KeyOp::Read);
        self.gen_refresh();
        if first {
            self.fit_generate_window();
        }
    }

    pub(super) fn close_generate(&mut self) {
        if let (Some(gw), Some(main)) = (&self.music_gen.window, self.state()) {
            crate::window_chrome::release_from_main(gw.window(), main.window());
            let _ = gw.hide();
        }
        self.music_gen.visible = false;
        self.stop_preview();
    }

    /// The title-bar close button: let go of the main window first.
    pub(super) fn generate_window_closing(&mut self) {
        if let (Some(gw), Some(main)) = (&self.music_gen.window, self.state()) {
            crate::window_chrome::release_from_main(gw.window(), main.window());
        }
        self.music_gen.visible = false;
        self.stop_preview();
    }

    fn fit_generate_window(&self) {
        let Some(gw) = &self.music_gen.window else {
            return;
        };
        if !self.music_gen.visible {
            return;
        }
        let height = gw.get_content_height().clamp(320.0, 760.0);
        let scale = gw.window().scale_factor();
        #[allow(clippy::cast_precision_loss)]
        let width = (gw.window().size().width as f32 / scale).max(520.0);
        gw.window().set_size(slint::LogicalSize::new(width, height));
    }

    /// Reads, saves or removes the key on a job thread; the result comes
    /// back through `poll_generate` to this window and to Settings.
    pub(super) fn key_job(&self, op: KeyOp) {
        let keys = Arc::clone(&self.music_gen.keys);
        let tx = self.music_gen.key_events.0.clone();
        self.scheduler
            .submit(Priority::Interactive, "keychain", move |_| {
                let op_ok = match op {
                    KeyOp::Read => None,
                    KeyOp::Save(key) => Some(
                        keys.set(&key)
                            .inspect_err(|e| warn!(error = %e, "cannot store the ElevenLabs key"))
                            .is_ok(),
                    ),
                    KeyOp::Remove => Some(
                        keys.delete()
                            .inspect_err(|e| warn!(error = %e, "cannot remove the ElevenLabs key"))
                            .is_ok(),
                    ),
                };
                let key = read_key(keys.as_ref());
                let _ = tx.send(KeyEvent {
                    has_key: key.is_some(),
                    hint: key
                        .as_deref()
                        .map(generate_view::key_hint)
                        .unwrap_or_default(),
                    op_ok,
                });
                Ok(())
            });
    }

    fn key_known(&mut self, ev: KeyEvent) {
        self.music_gen.has_key = Some(ev.has_key);
        if let Some(s) = self.gen_state() {
            s.set_has_key(ev.has_key);
        }
        if let Some(w) = self
            .music_gen
            .settings
            .as_ref()
            .and_then(slint::Weak::upgrade)
        {
            w.set_elevenlabs_key_set(ev.has_key);
            w.set_elevenlabs_key_hint(ev.hint.into());
            if let Some(ok) = ev.op_ok {
                w.set_elevenlabs_key_error(!ok);
                if ok {
                    w.set_elevenlabs_changing(false);
                }
            }
        }
        self.gen_refresh();
        self.fit_generate_window();
    }

    /// Recomputes the plan line and whether Generate may start. While a
    /// run or its result shows, the line keeps describing that run.
    pub(super) fn gen_refresh(&self) {
        let Some(s) = self.gen_state() else { return };
        let plan = Plan::for_show(total_duration(&self.project.clips));
        if self.music_gen.status.form_enabled() {
            s.set_track_count(i32::try_from(plan.count()).unwrap_or(i32::MAX));
            s.set_each_text(format::duration(plan.each()).into());
            s.set_total_text(format::duration(plan.total()).into());
        }
        s.set_can_generate(generate_view::can_generate(
            &s.get_description(),
            self.music_gen.has_key(),
            &plan,
            self.music_gen.status,
        ));
    }

    pub(super) fn generate_start(&mut self) {
        let Some(s) = self.gen_state() else { return };
        let description = s.get_description().trim().to_owned();
        let vocals = s.get_vocals();
        let model = generate_view::model_at(s.get_model_index());
        drop(s);
        let plan = Plan::for_show(total_duration(&self.project.clips));
        if !generate_view::can_generate(
            &description,
            self.music_gen.has_key(),
            &plan,
            self.music_gen.status,
        ) {
            return;
        }
        if let Some(hook) = &self.music_gen.model_hook {
            hook(model.id().to_owned());
        }
        let request = GenerateRequest {
            prompt: description,
            model,
            instrumental: !vocals,
            show_ms: plan.lengths_ms.iter().sum(),
        };
        let client = self.music_gen.client.clone();
        let keys = Arc::clone(&self.music_gen.keys);
        let dir = self.dirs.data.join(clipforge_online::generate::FOLDER);
        let (tx, rx) = crossbeam_channel::unbounded();
        info!(
            tracks = plan.count(),
            model = model.id(),
            "generating music"
        );
        let handle = self
            .scheduler
            .submit(Priority::Soon, "generate-music", move |ctx| {
                // The key is read here, never on the UI thread.
                let Some(key) = read_key(keys.as_ref()) else {
                    let _ = tx.send(GenEvent::Finished(Err(GenerateError::NoKey)));
                    return Ok(());
                };
                let progress_tx = tx.clone();
                let result = clipforge_online::generate(
                    &client,
                    &key,
                    &request,
                    &dir,
                    &ctx.token,
                    &mut |p| {
                        ctx.progress(p.clone());
                        let _ = progress_tx.send(GenEvent::Progress(p));
                    },
                );
                let outcome = match &result {
                    Ok(_) => Ok(()),
                    Err(GenerateError::Cancelled) => Err(JobError::Cancelled),
                    Err(e) => Err(JobError::Failed(e.to_string())),
                };
                let _ = tx.send(GenEvent::Finished(result));
                outcome
            });
        self.music_gen.run = Some(Run {
            token: handle.token,
            events: rx,
            lengths_ms: plan.lengths_ms,
        });
        if let Some(s) = self.gen_state() {
            s.set_progress(0.0);
            s.set_current_track(1);
            s.set_error(0);
            s.set_suggestion(SharedString::default());
        }
        self.set_gen_status(Status::Running);
    }

    /// "Cancel generation": the window is usable again at once; the job
    /// stops at its next check and removes what it wrote.
    pub(super) fn generate_cancel(&mut self) {
        if let Some(run) = self.music_gen.run.take() {
            run.token.cancel();
            self.music_gen.cancelled.push(run);
        }
        self.set_gen_status(Status::Compose);
    }

    /// Called from the timer: job events, the preview's end, and adding.
    pub(super) fn poll_generate(&mut self) {
        let key_events: Vec<KeyEvent> = self.music_gen.key_events.1.try_iter().collect();
        for ev in key_events {
            self.key_known(ev);
        }
        // Cancelled runs that finished anyway leave nothing behind.
        drain_cancelled(&mut self.music_gen.cancelled);
        if let Some(run) = &self.music_gen.run {
            let events: Vec<GenEvent> = run.events.try_iter().collect();
            let count = run.lengths_ms.len();
            for ev in events {
                match ev {
                    GenEvent::Progress(p) => {
                        let f = generate_view::fraction(&p);
                        if let Some(s) = self.gen_state() {
                            s.set_progress(f);
                            s.set_current_track(
                                i32::try_from(generate_view::current_track(f, count)).unwrap_or(1),
                            );
                        }
                    }
                    GenEvent::Finished(result) => {
                        let lengths = self
                            .music_gen
                            .run
                            .take()
                            .map(|r| r.lengths_ms)
                            .unwrap_or_default();
                        self.generate_finished(result, &lengths);
                    }
                }
            }
        }
        if self.music_gen.playing.is_some() && !self.preview.player.audio_busy() {
            self.music_gen.playing = None;
            self.sync_gen_tracks();
        }
        // The show's length changes while the user edits: keep the plan
        // line current (four times a second is plenty).
        if self.music_gen.visible
            && self
                .music_gen
                .last_refresh
                .is_none_or(|t| t.elapsed() >= Duration::from_millis(250))
        {
            self.music_gen.last_refresh = Some(Instant::now());
            self.gen_refresh();
        }
        if self.music_gen.adding_since.is_some() {
            self.poll_generated_adds();
        }
    }

    fn generate_finished(&mut self, result: Result<Vec<PathBuf>, GenerateError>, lengths: &[u64]) {
        let hidden = !self.music_gen.visible;
        match result {
            Ok(paths) => {
                info!(tracks = paths.len(), "music generated");
                self.music_gen.result = paths
                    .into_iter()
                    .enumerate()
                    .map(|(i, p)| (p, lengths.get(i).copied().unwrap_or(0)))
                    .collect();
                self.music_gen.playing = None;
                self.sync_gen_tracks();
                self.set_gen_status(Status::Result);
                if hidden {
                    self.status_text(|s| s.get_music_ready());
                }
            }
            Err(GenerateError::Cancelled) => self.set_gen_status(Status::Compose),
            // The key was removed meanwhile: the window's "API key needed".
            Err(GenerateError::NoKey) => {
                self.music_gen.has_key = Some(false);
                if let Some(s) = self.gen_state() {
                    s.set_has_key(false);
                }
                self.set_gen_status(Status::Compose);
                if hidden {
                    self.status_text(|s| s.get_music_failed());
                }
            }
            Err(e) => {
                warn!(error = %e, "music generation failed");
                if let Some(s) = self.gen_state() {
                    s.set_error(generate_view::error_code(&e));
                    s.set_suggestion(generate_view::suggestion(&e).unwrap_or("").into());
                }
                self.set_gen_status(Status::Failed);
                if hidden {
                    self.status_text(|s| s.get_music_failed());
                }
            }
        }
    }

    fn sync_gen_tracks(&self) {
        let Some(s) = self.gen_state() else { return };
        let rows: Vec<GeneratedTrack> = self
            .music_gen
            .result
            .iter()
            .enumerate()
            .map(|(i, (path, ms))| GeneratedTrack {
                title: path
                    .file_stem()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default()
                    .into(),
                duration_text: format::duration(generate_view::ms_to_ticks(*ms)).into(),
                playing: self.music_gen.playing == Some(i),
            })
            .collect();
        let current = s.get_tracks();
        // Update in place when the rows stay, so the buttons keep focus.
        if current.row_count() == rows.len() {
            for (i, row) in rows.into_iter().enumerate() {
                current.set_row_data(i, row);
            }
        } else {
            s.set_tracks(ModelRc::new(VecModel::from(rows)));
        }
    }

    /// Play / stop one generated track. Stops the timeline first.
    pub(super) fn generate_toggle_play(&mut self, index: i32) {
        let Ok(i) = usize::try_from(index) else {
            return;
        };
        if self.music_gen.playing == Some(i) {
            self.stop_preview();
            return;
        }
        let Some((path, _)) = self.music_gen.result.get(i) else {
            return;
        };
        let path = path.clone();
        self.set_playing(false);
        self.music_gen.playing = self.preview.player.play_file(&path).then_some(i);
        self.sync_gen_tracks();
    }

    pub(super) fn stop_preview(&mut self) {
        if self.music_gen.playing.take().is_some() {
            self.preview.player.stop_audio();
            self.sync_gen_tracks();
        }
    }

    /// The timeline started playing: the preview gave up the output.
    pub(super) fn preview_replaced(&mut self) {
        if self.music_gen.playing.take().is_some() {
            self.sync_gen_tracks();
        }
    }

    /// "Add to slideshow": import the tracks, then (once read) put them on
    /// the music track in one command.
    pub(super) fn generate_add(&mut self) {
        if self.music_gen.status != Status::Result || self.music_gen.result.is_empty() {
            return;
        }
        self.stop_preview();
        let paths: Vec<PathBuf> = self
            .music_gen
            .result
            .iter()
            .map(|(p, _)| p.clone())
            .collect();
        self.library.import(paths);
        self.music_gen.adding_since = Some(Instant::now());
        self.set_gen_status(Status::Adding);
        self.poll_generated_adds();
    }

    /// Waits until the library read every generated track, then appends
    /// them in order as ONE `SetMusic` (one undo step). Tracks the library
    /// cannot read are removed from it and deleted; if none is left the
    /// window says so and the project stays as it was.
    fn poll_generated_adds(&mut self) {
        let Some(since) = self.music_gen.adding_since else {
            return;
        };
        let mut probes = Vec::new();
        let mut refs = Vec::new();
        let mut ids = Vec::new();
        {
            let cat = self.library.catalogue();
            for (path, _) in &self.music_gen.result {
                let record = cat.find_by_path(path).ok().flatten();
                ids.push(record.as_ref().map(|r| r.id));
                let (probe, media) = match record {
                    Some(r) if r.probe == ProbeState::Done => match media_ref_for(&r) {
                        Some(m) if m.kind == clipforge_core::RefKind::Audio => {
                            (TrackProbe::Ready, Some(m))
                        }
                        _ => (TrackProbe::Failed, None),
                    },
                    Some(r) if matches!(r.probe, ProbeState::Failed(_)) => {
                        (TrackProbe::Failed, None)
                    }
                    _ => (TrackProbe::Waiting, None),
                };
                probes.push(probe);
                refs.push(media);
            }
        }
        let AddDecision::Finish { add, drop } =
            generate_view::add_decision(&probes, since.elapsed() >= ADD_TIMEOUT)
        else {
            return;
        };
        let added = add.len();
        let ready: Vec<_> = add.iter().filter_map(|&i| refs[i].clone()).collect();
        if let Some(cmd) = self.songs_command(ready) {
            self.apply(cmd);
        }
        if !drop.is_empty() {
            warn!(
                unreadable = drop.len(),
                "generated tracks could not be read"
            );
            let gone: Vec<_> = drop.iter().filter_map(|&i| ids[i]).collect();
            if let Err(e) = self.library.remove(&gone) {
                warn!(error = %e, "cannot remove unreadable tracks from the library");
            }
            let paths: Vec<PathBuf> = drop
                .iter()
                .map(|&i| self.music_gen.result[i].0.clone())
                .collect();
            clipforge_online::remove_files(&paths);
        }
        self.music_gen.adding_since = None;
        self.music_gen.result.clear();
        self.sync_gen_tracks();
        if added == 0 {
            if let Some(s) = self.gen_state() {
                s.set_error(generate_view::ERROR_UNREADABLE);
                s.set_suggestion(SharedString::default());
            }
            self.set_gen_status(Status::Failed);
            return;
        }
        self.set_gen_status(Status::Compose);
        self.close_generate();
        if drop.is_empty() {
            self.status_text(|s| {
                s.set_count(i32::try_from(added).unwrap_or(i32::MAX));
                s.get_added_songs()
            });
        } else {
            self.status_text(|s| {
                s.set_count(i32::try_from(drop.len()).unwrap_or(i32::MAX));
                s.get_skipped_items()
            });
        }
    }

    /// "Discard": delete the generated files; the project is untouched.
    pub(super) fn generate_discard(&mut self) {
        self.stop_preview();
        discard_files(&mut self.music_gen.result);
        self.sync_gen_tracks();
        self.set_gen_status(Status::Compose);
    }

    /// Quitting: a running generation stops, a result nobody added is
    /// discarded (its files would otherwise stay unused on disk).
    pub(super) fn generate_shutdown(&mut self) {
        if let Some(run) = self.music_gen.run.take() {
            run.token.cancel();
        }
        if self.music_gen.adding_since.is_none() {
            discard_files(&mut self.music_gen.result);
        }
    }

    /// Start-up: delete generated tracks the library does not know (a
    /// crash mid-run, or a result never added). Off the UI thread, idle.
    pub(super) fn sweep_generated(&self) {
        let dir = self.dirs.data.join(clipforge_online::generate::FOLDER);
        let library = Arc::clone(&self.library);
        self.scheduler
            .submit(Priority::Idle, "generated-music-sweep", move |_| {
                sweep_unknown(&dir, &|p| {
                    library.catalogue().find_by_path(p).ok().flatten().is_some()
                });
                Ok(())
            });
    }

    pub(super) fn generate_use_suggestion(&mut self) {
        if let Some(s) = self.gen_state() {
            let suggestion = s.get_suggestion();
            if !suggestion.is_empty() {
                s.set_description(suggestion);
            }
        }
        self.gen_refresh();
    }

    pub(super) fn generate_open_settings(&self) {
        if let Some(w) = self.state() {
            w.global::<Shell>().invoke_open_settings();
        }
    }
}

pub(super) fn open_terms() {
    if let Err(e) = clipforge_platform::open_uri(clipforge_online::elevenlabs::TERMS_URL) {
        warn!(error = %e, "cannot open the ElevenLabs terms");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(dir: &std::path::Path, name: &str) -> PathBuf {
        let p = dir.join(name);
        std::fs::write(&p, b"audio").unwrap();
        p
    }

    fn run() -> (crossbeam_channel::Sender<GenEvent>, Run) {
        let (tx, rx) = crossbeam_channel::unbounded();
        (
            tx,
            Run {
                token: CancellationToken::new(),
                events: rx,
                lengths_ms: vec![1000],
            },
        )
    }

    #[test]
    fn discard_deletes_the_files_and_forgets_them() {
        let dir = tempfile::tempdir().unwrap();
        let mut result = vec![
            (track(dir.path(), "a.mp3"), 1000),
            (track(dir.path(), "b.mp3"), 1000),
        ];
        discard_files(&mut result);
        assert!(result.is_empty());
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    #[test]
    fn cancelled_runs_are_drained_and_their_late_tracks_deleted() {
        let dir = tempfile::tempdir().unwrap();
        let late = track(dir.path(), "late.mp3");
        let (still_running_tx, still_running) = run();
        let (finished_tx, finished) = run();
        let (_, vanished) = run(); // sender dropped without a result
        let mut runs = vec![still_running, finished, vanished];
        finished_tx
            .send(GenEvent::Progress(Progress::of(1, 2, "")))
            .unwrap();
        finished_tx
            .send(GenEvent::Finished(Ok(vec![late.clone()])))
            .unwrap();
        drain_cancelled(&mut runs);
        assert_eq!(runs.len(), 1, "only the run still going stays");
        assert!(!late.exists());
        still_running_tx
            .send(GenEvent::Finished(Err(GenerateError::Cancelled)))
            .unwrap();
        drain_cancelled(&mut runs);
        assert!(runs.is_empty());
    }

    #[test]
    fn sweep_deletes_only_unknown_files() {
        let dir = tempfile::tempdir().unwrap();
        let known = track(dir.path(), "added.mp3");
        let stale = track(dir.path(), "crashed.mp3");
        std::fs::create_dir(dir.path().join("sub")).unwrap();
        let keep = known.clone();
        sweep_unknown(dir.path(), &move |p| p == keep);
        assert!(known.exists());
        assert!(!stale.exists());
        assert!(dir.path().join("sub").exists());
        // A missing folder is fine.
        sweep_unknown(&dir.path().join("missing"), &|_| false);
    }
}
