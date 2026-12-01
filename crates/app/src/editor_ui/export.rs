//! Export: the export window, the export job and its progress. Part of `editor_ui`;
//! works on the same `Inner` state.

use std::path::PathBuf;

use clipforge_export::{EncodePlan, ExportOptions, Exporter, FileSources, TimelineFrames};
use clipforge_jobs::{CancellationToken, JobError, Priority};
use clipforge_media::FfmpegLocation;
use clipforge_render::RenderQuality;
use slint::{ComponentHandle, SharedString};
use tracing::{info, warn};

use super::Inner;
use crate::ui::{EditorState, ExportState, ExportWindow};
use crate::{export_view, format};

pub(super) enum ExportEvent {
    Progress(f32),
    /// The report and what ffprobe found wrong with the file (empty: fine).
    /// Also the names of videos that could not be decoded (shown black).
    Finished(Result<(clipforge_export::ExportReport, Vec<String>, Vec<String>), String>),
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
