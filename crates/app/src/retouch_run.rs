//! The removal runner (#36, ADR-0024): the cancellable job that fills the
//! brushed area, the job that stores the result as a PNG under
//! `<data>/cleaned/`, and the lazily loaded model. No UI and no user-facing
//! text: failures are a `FailKind` the window words (rule 7).

#![allow(dead_code)] // until the window (ST-30) uses the runner

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use clipforge_core::project::Quarter;
use clipforge_jobs::{JobContext, JobError, JobHandle, Priority, Scheduler};
use clipforge_media::{Backends, Rotation, StillDecoder as _};
use clipforge_retouch::{Inpainter, Mask, Picture, RetouchError};
use tracing::{info, warn};

use crate::retouch_view::{self, FailKind, Stroke};

/// Under `AppDirs.data`.
pub(crate) const CLEANED_FOLDER: &str = "cleaned";

pub(crate) struct RemovalRequest {
    /// `picture_path()` of the media.
    pub(crate) source: PathBuf,
    /// The last kept pass (chained passes), else `None`.
    pub(crate) base: Option<Arc<Picture>>,
    /// Shown-fraction strokes.
    pub(crate) strokes: Vec<Stroke>,
    /// The library turn the window showed.
    pub(crate) turn: Quarter,
}

#[derive(Debug)]
pub(crate) enum RemovalOutcome {
    Done(Arc<Picture>),
    Cancelled,
    Failed(FailKind),
}

/// Runs a closure on the UI thread (the event loop). Tests pass their own.
type Deliver = Box<dyn FnOnce(Box<dyn FnOnce() + Send>) + Send>;

fn ui_thread() -> Deliver {
    Box::new(|f| {
        if let Err(e) = slint::invoke_from_event_loop(f) {
            warn!(error = %e, "cannot hand a removal result to the UI thread");
        }
    })
}

/// Delivers the outcome exactly once, also when the job never runs (it was
/// cancelled while queued) or panics.
struct Notify {
    done: Option<Box<dyn FnOnce(RemovalOutcome) + Send>>,
    deliver: Option<Deliver>,
    /// The job's own token, known once `submit` returned.
    token: Arc<OnceLock<clipforge_jobs::CancellationToken>>,
}

impl Notify {
    fn send(&mut self, outcome: RemovalOutcome) {
        if let (Some(done), Some(deliver)) = (self.done.take(), self.deliver.take()) {
            deliver(Box::new(move || done(outcome)));
        }
    }
}

impl Drop for Notify {
    fn drop(&mut self) {
        let outcome = if self
            .token
            .get()
            .is_some_and(clipforge_jobs::CancellationToken::is_cancelled)
        {
            RemovalOutcome::Cancelled
        } else {
            RemovalOutcome::Failed(FailKind::Model)
        };
        self.send(outcome);
    }
}

fn fail_kind(e: &RetouchError) -> FailKind {
    match e {
        RetouchError::ModelMissing => FailKind::ModelMissing,
        RetouchError::SizeMismatch => FailKind::Size,
        RetouchError::Write { .. } => FailKind::Save,
        _ => FailKind::Model,
    }
}

/// The job body: decode (unless `base`), rasterise at that size, remove.
fn run_removal(
    ctx: &JobContext,
    backends: &Backends,
    model: &dyn Inpainter,
    req: &RemovalRequest,
) -> RemovalOutcome {
    if ctx.check().is_err() {
        return RemovalOutcome::Cancelled;
    }
    let picture = match &req.base {
        Some(base) => Arc::clone(base),
        None => match backends.decode_scaled(&req.source, u32::MAX) {
            Ok(img) => Arc::new(Picture {
                width: img.width,
                height: img.height,
                rgba: img.rgba,
            }),
            Err(e) => {
                warn!(path = %req.source.display(), error = %e, "cannot decode the picture to clean");
                return RemovalOutcome::Failed(FailKind::Unreadable);
            }
        },
    };
    if ctx.check().is_err() {
        return RemovalOutcome::Cancelled;
    }
    let raster = retouch_view::rasterise(&req.strokes, req.turn, picture.width, picture.height);
    let mask = Mask {
        width: raster.width,
        height: raster.height,
        data: raster.data,
    };
    if (mask.width, mask.height) != (picture.width, picture.height) {
        return RemovalOutcome::Failed(FailKind::Size);
    }
    match clipforge_retouch::remove(&picture, &mask, model, ctx) {
        Ok(p) => RemovalOutcome::Done(Arc::new(p)),
        Err(RetouchError::Cancelled) => RemovalOutcome::Cancelled,
        Err(e) => {
            warn!(error = %e, "object removal failed");
            RemovalOutcome::Failed(fail_kind(&e))
        }
    }
}

/// Decodes `source` at full size with its file orientation unless `base` is
/// set, removes the brushed area in a `Priority::Interactive` job
/// "remove-objects" and calls `done` on the UI thread. `progress` gets 0.0 at
/// the start and 1.0 at the end, on the job thread; the four model steps are
/// reported as `JobEvent::Progress` of the returned handle.
pub(crate) fn submit_removal(
    scheduler: &Scheduler,
    backends: Arc<Backends>,
    model: Arc<dyn Inpainter>,
    req: RemovalRequest,
    progress: impl Fn(f32) + Send + 'static,
    done: impl FnOnce(RemovalOutcome) + Send + 'static,
) -> JobHandle {
    submit_removal_via(scheduler, backends, model, req, progress, done, ui_thread())
}

fn submit_removal_via(
    scheduler: &Scheduler,
    backends: Arc<Backends>,
    model: Arc<dyn Inpainter>,
    req: RemovalRequest,
    progress: impl Fn(f32) + Send + 'static,
    done: impl FnOnce(RemovalOutcome) + Send + 'static,
    deliver: Deliver,
) -> JobHandle {
    let token = Arc::new(OnceLock::new());
    let notify = Notify {
        done: Some(Box::new(done)),
        deliver: Some(deliver),
        token: Arc::clone(&token),
    };
    let handle = scheduler.submit(Priority::Interactive, "remove-objects", move |ctx| {
        let mut notify = notify;
        progress(0.0);
        let outcome = run_removal(ctx, &backends, model.as_ref(), &req);
        progress(1.0);
        let result = match &outcome {
            RemovalOutcome::Done(_) => Ok(()),
            RemovalOutcome::Cancelled => Err(JobError::Cancelled),
            RemovalOutcome::Failed(k) => Err(JobError::Failed(format!("{k:?}"))),
        };
        notify.send(outcome);
        result
    });
    let _ = token.set(handle.token.clone());
    handle
}

/// Writes the final picture as PNG under `dir` in a `Priority::Interactive`
/// job "save-cleaned"; `done` runs on the UI thread.
pub(crate) fn submit_save(
    scheduler: &Scheduler,
    dir: PathBuf,
    picture: Arc<Picture>,
    done: impl FnOnce(Result<PathBuf, FailKind>) + Send + 'static,
) -> JobHandle {
    submit_save_via(scheduler, dir, picture, done, ui_thread())
}

fn submit_save_via(
    scheduler: &Scheduler,
    dir: PathBuf,
    picture: Arc<Picture>,
    done: impl FnOnce(Result<PathBuf, FailKind>) + Send + 'static,
    deliver: Deliver,
) -> JobHandle {
    scheduler.submit(Priority::Interactive, "save-cleaned", move |_| {
        let result = clipforge_retouch::write_png(&picture, &dir).map_err(|e| {
            warn!(error = %e, "cannot store the cleaned picture");
            FailKind::Save
        });
        let ok = result.is_ok();
        deliver(Box::new(move || done(result)));
        if ok {
            Ok(())
        } else {
            Err(JobError::Failed("save".into()))
        }
    })
}

static MODEL: OnceLock<Mutex<Option<Arc<dyn Inpainter>>>> = OnceLock::new();

fn model_cell() -> &'static Mutex<Option<Arc<dyn Inpainter>>> {
    MODEL.get_or_init(|| Mutex::new(None))
}

/// The model, loaded on first use and shared by all windows. Loading can
/// take a moment: call it from a job, not the UI thread.
pub(crate) fn shared_model() -> Result<Arc<dyn Inpainter>, FailKind> {
    let mut cell = model_cell().lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(m) = cell.as_ref() {
        return Ok(Arc::clone(m));
    }
    let path = clipforge_retouch::model_path().ok_or(FailKind::ModelMissing)?;
    match clipforge_retouch::load_model(&path) {
        Ok(m) => {
            info!(path = %path.display(), "object removal model loaded");
            let m: Arc<dyn Inpainter> = Arc::from(m);
            *cell = Some(Arc::clone(&m));
            Ok(m)
        }
        Err(e) => {
            warn!(path = %path.display(), error = %e, "cannot load the object removal model");
            Err(fail_kind(&e))
        }
    }
}

#[cfg(test)]
pub(crate) fn set_test_model(model: Arc<dyn Inpainter>) {
    *model_cell().lock().unwrap_or_else(PoisonError::into_inner) = Some(model);
}

/// Upright size of the picture (file orientation applied) without decoding it.
pub(crate) fn picture_size(backends: &Backends, source: &Path) -> Result<(u32, u32), FailKind> {
    use clipforge_media::Prober as _;
    let info = backends.probe(source).map_err(|e| {
        warn!(path = %source.display(), error = %e, "cannot read the picture size");
        FailKind::Unreadable
    })?;
    let (Some(w), Some(h)) = (info.width, info.height) else {
        return Err(FailKind::Unreadable);
    };
    Ok(match info.rotation {
        Rotation::Cw90 | Rotation::Cw270 => (h, w),
        _ => (w, h),
    })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::panic)]
    use std::sync::mpsc;

    use clipforge_retouch::testing::FlatInpainter;

    use super::*;
    use crate::test_support::{env, fixture};

    fn inline() -> Deliver {
        Box::new(|f| f())
    }

    fn stroke() -> Vec<Stroke> {
        vec![Stroke {
            radius: 0.05,
            points: vec![(0.4, 0.4), (0.6, 0.6)],
        }]
    }

    fn request(name: &str) -> RemovalRequest {
        RemovalRequest {
            source: fixture(name),
            base: None,
            strokes: stroke(),
            turn: Quarter::None,
        }
    }

    fn run(
        e: &crate::test_support::TestEnv,
        req: RemovalRequest,
        cancel_first: bool,
    ) -> (RemovalOutcome, Vec<f32>) {
        let (tx, rx) = mpsc::channel();
        let (ptx, prx) = mpsc::channel();
        let handle = submit_removal_via(
            &e.scheduler,
            Arc::new(e.backends.clone()),
            Arc::new(FlatInpainter),
            req,
            move |p| {
                let _ = ptx.send(p);
            },
            move |o| {
                let _ = tx.send(o);
            },
            inline(),
        );
        if cancel_first {
            handle.cancel();
        }
        e.run_jobs();
        (rx.try_recv().unwrap(), prx.try_iter().collect())
    }

    #[test]
    fn removal_keeps_the_picture_size() {
        let e = env();
        let (out, progress) = run(&e, request("photo_landscape.jpg"), false);
        let RemovalOutcome::Done(p) = out else {
            panic!("{out:?}");
        };
        let (w, h) = picture_size(&e.backends, &fixture("photo_landscape.jpg")).unwrap();
        assert_eq!((p.width, p.height), (w, h));
        assert_eq!(progress, [0.0, 1.0]);
    }

    #[test]
    fn a_base_is_used_without_decoding_the_source() {
        let base = Arc::new(Picture {
            width: 100,
            height: 80,
            rgba: vec![200; 100 * 80 * 4],
        });
        let req = RemovalRequest {
            source: "/does/not/exist.jpg".into(),
            base: Some(base),
            strokes: stroke(),
            turn: Quarter::None,
        };
        let e = env();
        let (out, _) = run(&e, req, false);
        let RemovalOutcome::Done(p) = out else {
            panic!("{out:?}");
        };
        assert_eq!((p.width, p.height), (100, 80));
    }

    #[test]
    fn cancelled_before_running_reports_cancelled() {
        let e = env();
        let (out, _) = run(&e, request("photo_landscape.jpg"), true);
        assert!(!e.dirs.data.join(CLEANED_FOLDER).exists());
        assert!(matches!(out, RemovalOutcome::Cancelled), "{out:?}");
    }

    #[test]
    fn a_broken_file_is_unreadable() {
        let e = env();
        let (out, _) = run(&e, request("broken_truncated.jpg"), false);
        assert!(
            matches!(out, RemovalOutcome::Failed(FailKind::Unreadable)),
            "{out:?}"
        );
    }

    #[test]
    fn model_errors_map_to_fail_kinds() {
        assert_eq!(
            fail_kind(&RetouchError::ModelMissing),
            FailKind::ModelMissing
        );
        assert_eq!(fail_kind(&RetouchError::SizeMismatch), FailKind::Size);
        assert_eq!(fail_kind(&RetouchError::Model("x".into())), FailKind::Model);
        assert_eq!(fail_kind(&RetouchError::EmptyMask), FailKind::Model);
    }

    #[test]
    fn save_writes_one_png_under_the_folder() {
        let e = env();
        let dir = e.dirs.data.join(CLEANED_FOLDER);
        let (tx, rx) = mpsc::channel();
        submit_save_via(
            &e.scheduler,
            dir.clone(),
            Arc::new(Picture {
                width: 4,
                height: 3,
                rgba: vec![9; 48],
            }),
            move |r| {
                let _ = tx.send(r);
            },
            inline(),
        );
        e.run_jobs();
        let path = rx.try_recv().unwrap().unwrap();
        assert_eq!(path.parent().unwrap(), dir);
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
    }

    #[test]
    fn save_failure_is_a_save_error() {
        let e = env();
        let blocker = e.dirs.data.join("file");
        std::fs::write(&blocker, b"x").unwrap();
        let (tx, rx) = mpsc::channel();
        submit_save_via(
            &e.scheduler,
            blocker.join("cleaned"),
            Arc::new(Picture {
                width: 1,
                height: 1,
                rgba: vec![0; 4],
            }),
            move |r| {
                let _ = tx.send(r);
            },
            inline(),
        );
        e.run_jobs();
        assert_eq!(rx.try_recv().unwrap(), Err(FailKind::Save));
    }

    #[test]
    fn picture_size_of_the_portrait_png() {
        let e = env();
        let (w, h) = picture_size(&e.backends, &fixture("photo_portrait.png")).unwrap();
        assert!(h > w);
        assert_eq!(
            picture_size(&e.backends, &fixture("broken_truncated.jpg")),
            Err(FailKind::Unreadable)
        );
    }

    #[test]
    fn the_test_model_is_shared() {
        set_test_model(Arc::new(FlatInpainter));
        assert_eq!(shared_model().unwrap().size(), 64);
    }
}
