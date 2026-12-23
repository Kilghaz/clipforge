//! Export: the export window, the export job and its progress. Part of `editor_ui`;
//! works on the same `Inner` state.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use clipforge_export::{EncodePlan, ExportOptions, Exporter, FileSources, TimelineFrames};
use clipforge_jobs::{CancellationToken, JobError, Priority};
use clipforge_media::FfmpegLocation;
use clipforge_render::RenderQuality;
use slint::{ComponentHandle, SharedString};
use tracing::{info, warn};

use super::Inner;
use super::sharpness::ClipSharpness;
use crate::ui::{BlurryRow, EditorState, ExportState, ExportWindow};
use crate::{export_view, format};

pub(super) enum ExportEvent {
    Progress(f32),
    /// The report and what ffprobe found wrong with the file (empty: fine).
    /// Also the names of videos that could not be decoded (shown black).
    Finished(Result<(clipforge_export::ExportReport, Vec<String>, Vec<String>), String>),
}

/// What "Export…" does next (#30).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ExportGate {
    /// Scores are still coming in; the export window shows "Checking sharpness…".
    Wait,
    /// Nothing to warn about: ask for the file.
    Proceed,
    /// The blurry-photos question is open.
    Warn,
}

/// Asks for the file and starts the export, with no borrow held while the
/// file dialog runs its own loop.
pub(super) fn prompt_and_run(inner: &Rc<RefCell<Inner>>) {
    let Some((ew, suggested, extension)) = inner.borrow().export_prompt() else {
        return;
    };
    let dialog = crate::dialog_parent::parented(
        rfd::FileDialog::new()
            .add_filter(extension.to_uppercase(), &[extension])
            .set_file_name(suggested),
        ew.window(),
    );
    if let Some(output) = dialog.save_file() {
        inner.borrow_mut().export_run(output);
    }
}

pub(super) struct ExportRun {
    token: CancellationToken,
    events: crossbeam_channel::Receiver<ExportEvent>,
    started: std::time::Instant,
}

impl Inner {
    /// The export window's state, if the window exists.
    pub(super) fn export_state(&self) -> Option<ExportState<'_>> {
        self.export_window
            .as_ref()
            .map(slint::ComponentHandle::global::<ExportState>)
    }

    /// Opens the export window, or brings it back.
    pub(super) fn open_export(&mut self) {
        if self.project.clips.is_empty() && self.export.is_none() {
            return;
        }
        self.set_export_unseen(false);
        let first = !self.export_window_visible;
        if let Some(ew) = &self.export_window {
            if let Err(e) = ew.show() {
                warn!(error = %e, "cannot show the export window");
                return;
            }
            self.export_window_visible = true;
            crate::window_chrome::dark_title_bar(ew.window());
            // Owned by the main window like every tool window (DESIGN §3).
            if let Some(main) = self.state() {
                crate::window_chrome::keep_above_main(ew.window(), main.window());
            }
        }
        self.export_refresh();
        if first {
            self.fit_export_window();
        }
    }

    /// Every way of quitting (window close, File > Exit, Cmd/Ctrl+Q): a
    /// running export asks first instead of running on without a window.
    pub(super) fn request_quit(&mut self) {
        self.duration_finish();
        if self.export.is_some() {
            if let Some(w) = self.state() {
                w.global::<EditorState>().set_quit_confirm_open(true);
            }
            return;
        }
        self.close_export();
        let _ = slint::quit_event_loop();
    }

    /// "Cancel export and quit" in the quit question.
    pub(super) fn quit_cancel_export(&mut self) {
        if let Some(run) = self.export.take() {
            run.token.cancel();
        }
        if let Some(w) = self.state() {
            w.global::<EditorState>().set_quit_confirm_open(false);
        }
        self.close_export();
        let _ = slint::quit_event_loop();
    }

    /// Undoes the ownership before the export window hides (macOS would
    /// bring an attached window back with the main one).
    pub(super) fn release_export_window(&self) {
        if let (Some(ew), Some(main)) = (&self.export_window, self.state()) {
            crate::window_chrome::release_from_main(ew.window(), main.window());
        }
    }

    pub(super) fn close_export(&mut self) {
        self.export_check_stop();
        self.release_export_window();
        if let Some(ew) = &self.export_window {
            let _ = ew.hide();
        }
        self.export_window_visible = false;
    }

    /// Fits the window height to its content (Advanced open or closed),
    /// within 320..760 px; the content scrolls beyond that.
    pub(super) fn fit_export_window(&self) {
        let Some(ew) = &self.export_window else {
            return;
        };
        let height = ew.get_content_height().clamp(320.0, 760.0);
        let scale = ew.window().scale_factor();
        #[allow(clippy::cast_precision_loss)]
        let width = (ew.window().size().width as f32 / scale).max(520.0);
        ew.window().set_size(slint::LogicalSize::new(width, height));
    }

    // Status, progress, time left and "unseen" live in both windows: the
    // export window shows them in full, the toolbar button in brief.
    pub(super) fn set_export_status(&self, status: i32) {
        if let Some(es) = self.export_state() {
            es.set_export_status(status);
        }
        if let Some(w) = self.state() {
            w.global::<EditorState>().set_export_status(status);
        }
    }

    pub(super) fn set_export_progress(&self, progress: f32, minutes_left: i32) {
        if let Some(es) = self.export_state() {
            es.set_export_progress(progress);
            es.set_export_minutes_left(minutes_left);
        }
        if let Some(w) = self.state() {
            let s = w.global::<EditorState>();
            s.set_export_progress(progress);
            s.set_export_minutes_left(minutes_left);
        }
    }

    pub(super) fn set_export_unseen(&self, unseen: bool) {
        if let Some(w) = self.state() {
            w.global::<EditorState>().set_export_unseen(unseen);
        }
    }

    /// The window's options as `ExportOptions`.
    pub(super) fn export_options(s: &ExportState<'_>) -> ExportOptions {
        let index = |i: i32| usize::try_from(i).unwrap_or(0);
        export_view::options(&export_view::DialogState {
            resolution: index(s.get_export_resolution_index()),
            quality: index(s.get_export_quality_index()),
            youtube: s.get_export_youtube(),
            hdr: s.get_export_hdr() && s.get_export_hdr_availability() == 0,
            codec: index(s.get_export_codec_index()),
            frame_rate: index(s.get_export_frame_rate_index()),
            video_bitrate: index(s.get_export_video_bitrate_index()),
            audio_bitrate: index(s.get_export_audio_bitrate_index()),
            container: index(s.get_export_container_index()),
        })
    }

    /// Recomputes the HDR availability and the summary line.
    pub(super) fn export_refresh(&self) {
        let Some(s) = self.export_state() else { return };
        let hdr = export_view::hdr_availability(&self.project, self.worker.hdr_capable());
        s.set_export_hdr_availability(hdr.code());
        let summary = export_view::summary(&Self::export_options(&s), &self.project);
        s.set_export_size_text(format::bytes(summary.bytes).into());
        s.set_export_codec_name(summary.codec.into());
        s.set_export_video_mbps(summary.video_mbps);
        s.set_export_audio_kbps(i32::try_from(summary.audio_kbps).unwrap_or(0));
        s.set_export_auto_video_mbps(summary.auto_video_mbps);
        s.set_export_auto_audio_kbps(i32::try_from(summary.auto_audio_kbps).unwrap_or(0));
        #[allow(clippy::cast_possible_truncation)]
        s.set_export_project_fps(self.project.settings.frame_rate.as_f64() as f32);
        s.set_export_extension(summary.extension.into());
        let playback = self.hevc_playback.get().copied().flatten();
        s.set_export_hevc_hint(export_view::hevc_hint(&summary, playback));
        // Files that went back to cloud-only are downloaded while exporting;
        // say so. Only while the window shows (one stat per file).
        if self.export_window_visible {
            let in_cloud = export_view::media_in_use(&self.project)
                .into_iter()
                .filter(|p| {
                    clipforge_platform::cloud_status(p)
                        == clipforge_platform::CloudStatus::Placeholder
                })
                .count();
            s.set_export_cloud_count(i32::try_from(in_cloud).unwrap_or(i32::MAX));
        }
    }

    pub(super) fn export_reveal(&self) {
        if let Some(path) = &self.last_export
            && let Err(e) = clipforge_platform::reveal_in_file_manager(path)
        {
            warn!(error = %e, "reveal failed");
        }
    }

    /// "Export…": remembers the chosen size as the one #30 judges photos
    /// against, scores the timeline at it, and says what happens next.
    pub(super) fn export_begin(&mut self) -> ExportGate {
        if self.export.is_some() || self.project.clips.is_empty() {
            return ExportGate::Proceed;
        }
        let Some(s) = self.export_state() else {
            return ExportGate::Proceed;
        };
        let resolution = Self::export_options(&s).resolution;
        if self.project.export_resolution != Some(resolution) {
            // Not a command: no undo step, but the project is saved.
            self.project.export_resolution = Some(resolution);
            self.dirty_since.get_or_insert_with(std::time::Instant::now);
        }
        let out = self.project.reference_frame();
        self.export_check = Some(out);
        if self.score_timeline(out, Priority::Interactive) > 0 {
            if let Some(s) = self.export_state() {
                s.set_export_checking(true);
            }
            return ExportGate::Wait;
        }
        self.export_gate()
    }

    /// An option changed in the window: the size the scores are checked at
    /// may differ, so the wait ends.
    pub(super) fn export_options_changed(&mut self) {
        self.export_check_stop();
        self.export_refresh();
    }

    /// Ends the wait for scores (window closed, options changed).
    fn export_check_stop(&mut self) {
        self.export_check = None;
        self.export_blurry.clear();
        if let Some(s) = self.export_state() {
            s.set_export_checking(false);
            s.set_blurry_open(false);
        }
    }

    /// All scores are in: opens the question when photos look soft.
    fn export_gate(&mut self) -> ExportGate {
        let Some(out) = self.export_check.take() else {
            return ExportGate::Proceed;
        };
        if let Some(s) = self.export_state() {
            s.set_export_checking(false);
        }
        let collage = self.collage_label();
        let blurry = export_view::blurry_clips(
            &self.project,
            |id| match self.clip_sharpness(id, out) {
                ClipSharpness::Score(score) => Some(score),
                // Failed: cannot be judged, no warning.
                _ => None,
            },
            &collage,
        );
        if blurry.is_empty() {
            return ExportGate::Proceed;
        }
        let rows: Vec<BlurryRow> = blurry
            .iter()
            .map(|b| BlurryRow {
                name: b.name.as_str().into(),
                level: b.level.index(),
                score: i32::from(b.score),
            })
            .collect();
        self.export_blurry = blurry.iter().map(|b| b.clip).collect();
        if let Some(s) = self.export_state() {
            s.set_blurry_rows(slint::ModelRc::new(slint::VecModel::from(rows)));
            s.set_blurry_open(true);
        }
        ExportGate::Warn
    }

    fn collage_label(&self) -> String {
        self.state()
            .map(|w| w.global::<crate::ui::Strings>().get_collage().to_string())
            .unwrap_or_default()
    }

    /// Tick: the scores the export waits for may have arrived.
    pub(super) fn poll_export_check(&mut self) {
        let Some(out) = self.export_check else { return };
        if self.sharpness_pending(out) > 0 {
            return;
        }
        if self.export_gate() == ExportGate::Proceed
            && let Some(ew) = &self.export_window
        {
            // The file dialog runs its own loop: not from inside this borrow.
            let weak = ew.as_weak();
            slint::Timer::single_shot(Duration::ZERO, move || {
                if let Some(ew) = weak.upgrade() {
                    ew.global::<ExportState>().invoke_export_proceed();
                }
            });
        }
    }

    /// "Cancel" (or Esc) in the blurry-photos question, and the first step
    /// of the other two answers.
    pub(super) fn export_blurry_close(&mut self) {
        self.export_blurry.clear();
        if let Some(s) = self.export_state() {
            s.set_blurry_open(false);
        }
    }

    /// A listed photo: no export; the clip is selected on the timeline.
    pub(super) fn export_blurry_show(&mut self, row: usize) {
        let Some(&id) = self.export_blurry.get(row) else {
            return;
        };
        self.export_blurry_close();
        self.close_export();
        if !self.project.clips.iter().any(|c| c.id == id) {
            return;
        }
        self.leave_music();
        self.leave_texts();
        self.selection.clear();
        self.selection.ids.insert(id);
        self.selection.anchor = Some(id);
        self.selection.focus = Some(id);
        self.preview_dirty = true;
        self.sync_timeline();
        self.reveal_focused_clip();
    }

    /// The export window and suggested file name, when an export may start.
    /// The caller picks the file with no borrow held, then calls
    /// [`Self::export_run`].
    pub(super) fn export_prompt(&self) -> Option<(ExportWindow, String, &'static str)> {
        if self.export.is_some() || self.project.clips.is_empty() {
            return None;
        }
        self.state()?;
        let ew = self
            .export_window
            .as_ref()
            .map(ComponentHandle::clone_strong)?;
        let options = Self::export_options(&ew.global::<ExportState>());
        let extension = EncodePlan::build(
            &options,
            self.project.settings.aspect,
            self.project.settings.frame_rate,
        )
        .container_extension;
        let suggested = format!(
            "{}.{extension}",
            if self.project.name.is_empty() {
                "slideshow"
            } else {
                self.project.name.as_str()
            }
        );
        Some((ew, suggested, extension))
    }

    /// Starts the export into `output` (picked after [`Self::export_prompt`]).
    pub(super) fn export_run(&mut self, output: PathBuf) {
        if self.export.is_some() || self.project.clips.is_empty() {
            return;
        }
        let Some(w) = self.state() else { return };
        // A handle of our own: the global borrows it, not `self`.
        let Some(ew) = self
            .export_window
            .as_ref()
            .map(ComponentHandle::clone_strong)
        else {
            return;
        };
        let s = ew.global::<ExportState>();
        let options = Self::export_options(&s);
        let Some(location) = FfmpegLocation::discover() else {
            s.set_export_message(w.global::<crate::ui::Strings>().get_ffmpeg_missing());
            self.set_export_status(3);
            return;
        };
        let plan = EncodePlan::build(
            &options,
            self.project.settings.aspect,
            self.project.settings.frame_rate,
        );
        let project = self.project.clone();
        let hdr = options.hdr;
        let frame_rate = plan.frame_rate;
        let sources = FileSources::for_project(&project, self.backends.clone());
        let quality = RenderQuality::Full(options.resolution);
        let (tx, rx) = crossbeam_channel::unbounded();
        let handle = self
            .scheduler
            .submit(Priority::Interactive, "export", move |ctx| {
                let probe_cli = clipforge_media::FfmpegCli::new(location.clone());
                let exporter = match Exporter::new(location.ffmpeg) {
                    Ok(e) => e,
                    Err(e) => {
                        let _ = tx.send(ExportEvent::Finished(Err(e.to_string())));
                        return Err(JobError::Failed(e.to_string()));
                    }
                };
                // The export gets its own GPU device (or the CPU fallback).
                let compositor = clipforge_render::best_renderer();
                info!(renderer = compositor.name(), "export renderer");
                // Audio first: it is small and lets ffmpeg mux in one pass.
                let wav_path = output.with_extension("clipforge-audio.wav");
                let audio = if clipforge_export::audio::has_audio(&project) {
                    let token = ctx.token.clone();
                    let keep_going = move || !token.is_cancelled();
                    match clipforge_export::audio::write_mix(
                        &wav_path,
                        &project,
                        &sources,
                        &keep_going,
                    ) {
                        Ok(()) => Some(wav_path.clone()),
                        Err(e) => {
                            warn!(error = %e, "could not write audio mix; exporting without sound");
                            None
                        }
                    }
                } else {
                    None
                };
                let mut frames =
                    TimelineFrames::new(&project, compositor.as_ref(), &sources, quality)
                        .frame_rate(frame_rate)
                        .hdr(hdr);
                let progress_tx = tx.clone();
                let result = exporter.run(
                    &plan,
                    &mut frames,
                    audio.as_deref(),
                    &output,
                    &ctx.token,
                    |p| {
                        #[allow(clippy::cast_precision_loss)]
                        let f = if p.frames_total > 0 {
                            p.frames_sent as f32 / p.frames_total as f32
                        } else {
                            0.0
                        };
                        let _ = progress_tx.send(ExportEvent::Progress(f));
                    },
                );
                let _ = std::fs::remove_file(&wav_path);
                // Check the file against the plan before calling it done.
                let result = result.map(|report| {
                    let problems = clipforge_export::verify(
                        &probe_cli,
                        &plan,
                        report.frames,
                        audio.is_some(),
                        &report.output,
                    );
                    let undecodable = sources
                        .undecodable()
                        .into_iter()
                        .filter_map(|id| project.media_ref(id).map(|m| m.name.clone()))
                        .collect();
                    (
                        report,
                        problems.iter().map(ToString::to_string).collect(),
                        undecodable,
                    )
                });
                let _ = tx.send(ExportEvent::Finished(result.map_err(|e| e.to_string())));
                Ok(())
            });
        self.export = Some(ExportRun {
            token: handle.token,
            events: rx,
            started: std::time::Instant::now(),
        });
        s.set_export_message(SharedString::default());
        s.set_export_undecodable(SharedString::default());
        self.set_export_status(1);
        self.set_export_progress(0.0, -1);
        self.set_export_unseen(false);
    }

    pub(super) fn export_cancel(&self) {
        if let Some(run) = &self.export {
            run.token.cancel();
        }
    }

    pub(super) fn poll_export(&mut self) {
        let Some(run) = &self.export else { return };
        let events: Vec<ExportEvent> = run.events.try_iter().collect();
        let started = run.started;
        if events.is_empty() {
            return;
        }
        // A handle of our own: the global borrows it, not `self`.
        let Some(ew) = self
            .export_window
            .as_ref()
            .map(ComponentHandle::clone_strong)
        else {
            return;
        };
        let s = ew.global::<ExportState>();
        let hidden = !self.export_window_visible;
        for ev in events {
            match ev {
                ExportEvent::Progress(f) => {
                    let left = export_view::minutes_left(started.elapsed(), f);
                    self.set_export_progress(
                        f,
                        left.map_or(-1, |m| i32::try_from(m).unwrap_or(-1)),
                    );
                }
                ExportEvent::Finished(Ok((report, problems, undecodable))) => {
                    info!(?report, ?problems, ?undecodable, "export finished");
                    let clean = problems.is_empty() && undecodable.is_empty();
                    self.set_export_status(if clean { 2 } else { 4 });
                    s.set_export_undecodable(undecodable.join(", ").into());
                    self.set_export_progress(1.0, -1);
                    s.set_export_output_name(
                        report
                            .output
                            .file_name()
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or_default()
                            .into(),
                    );
                    s.set_export_size_text(format::bytes(report.bytes).into());
                    s.set_export_message(problems.join("; ").into());
                    self.set_export_unseen(hidden);
                    self.last_export = Some(report.output);
                    self.export = None;
                }
                ExportEvent::Finished(Err(e)) => {
                    warn!(error = %e, "export failed");
                    s.set_export_message(e.into());
                    self.set_export_status(3);
                    self.set_export_unseen(hidden);
                    self.export = None;
                }
            }
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;
    use crate::test_support::env;
    use clipforge_core::{Resolution, Ticks};
    use slint::Model;

    fn editor_with_photo() -> (
        crate::test_support::TestEnv,
        crate::editor_ui::EditorController,
    ) {
        let e = env();
        let ids = e.import(&["photo_landscape.jpg"], None);
        let c = e.editor();
        c.inner.borrow_mut().add_media(&ids);
        (e, c)
    }

    #[test]
    fn a_blurry_photo_opens_the_question_after_the_scores_arrive() {
        let (e, c) = editor_with_photo();
        let mut i = c.inner.borrow_mut();
        assert_eq!(i.export_begin(), ExportGate::Wait);
        let s = i.export_state().unwrap();
        assert!(s.get_export_checking());
        assert!(!s.get_blurry_open());
        drop(s);
        e.run_jobs();
        assert!(i.pick_up_sharpness());
        i.poll_export_check();
        let s = i.export_state().unwrap();
        assert!(!s.get_export_checking());
        assert!(s.get_blurry_open());
        assert_eq!(s.get_blurry_rows().row_count(), 1);
        assert_eq!(s.get_blurry_rows().row_data(0).unwrap().level, 2);
        assert_eq!(i.export_blurry, vec![i.project.clips[0].id]);
    }

    #[test]
    fn starting_an_export_remembers_the_size_without_an_undo_step() {
        let (_e, c) = editor_with_photo();
        let mut i = c.inner.borrow_mut();
        assert_eq!(i.project.export_resolution, None);
        i.dirty_since = None;
        let undo = i.history.can_undo();
        i.export_begin();
        assert_eq!(i.project.export_resolution, Some(Resolution::FullHd));
        assert!(i.dirty_since.is_some(), "the project is saved");
        assert_eq!(i.history.can_undo(), undo);
    }

    #[test]
    fn cancel_closes_the_question_and_keeps_the_window() {
        let (e, c) = editor_with_photo();
        let mut i = c.inner.borrow_mut();
        i.export_begin();
        e.run_jobs();
        i.pick_up_sharpness();
        i.poll_export_check();
        i.export_window_visible = true;
        i.export_blurry_close();
        assert!(!i.export_state().unwrap().get_blurry_open());
        assert!(i.export.is_none());
        assert!(i.export_window_visible);
    }

    #[test]
    fn a_listed_photo_selects_its_clip_and_closes_the_export_window() {
        let (e, c) = editor_with_photo();
        let mut i = c.inner.borrow_mut();
        i.export_begin();
        e.run_jobs();
        i.pick_up_sharpness();
        i.poll_export_check();
        i.export_window_visible = true;
        let id = i.project.clips[0].id;
        i.export_blurry_show(0);
        assert!(i.selection.ids.contains(&id));
        assert_eq!(i.selection.ids.len(), 1);
        assert!(!i.export_window_visible);
        assert!(!i.export_state().unwrap().get_blurry_open());
        assert!(i.export.is_none());
    }

    #[test]
    fn a_timeline_without_photos_goes_straight_to_the_file() {
        let e = env();
        let c = e.editor();
        let mut i = c.inner.borrow_mut();
        i.project.clips.push(clipforge_core::Clip::title(
            clipforge_core::project::TitleBackground::Black,
            Ticks::from_seconds(2),
        ));
        assert_eq!(i.export_begin(), ExportGate::Proceed);
        assert!(!i.export_state().unwrap().get_blurry_open());
    }

    #[test]
    fn a_photo_that_cannot_be_judged_gives_no_warning() {
        let (_e, c) = editor_with_photo();
        let mut i = c.inner.borrow_mut();
        let media = i.project.clips[0].media;
        if let Some(m) = i.project.media.get_mut(&media) {
            m.pixel_size = None;
        }
        assert_eq!(i.export_begin(), ExportGate::Proceed);
    }

    #[test]
    fn closing_the_window_ends_the_wait() {
        let (e, c) = editor_with_photo();
        let mut i = c.inner.borrow_mut();
        assert_eq!(i.export_begin(), ExportGate::Wait);
        i.close_export();
        assert!(!i.export_state().unwrap().get_export_checking());
        e.run_jobs();
        i.pick_up_sharpness();
        i.poll_export_check();
        assert!(!i.export_state().unwrap().get_blurry_open());
    }
}
