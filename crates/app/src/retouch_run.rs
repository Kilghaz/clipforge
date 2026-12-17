//! The removal runner (#36, ADR-0024): the cancellable job that fills the
//! brushed area, the job that stores the result as a PNG under
//! `<data>/cleaned/`, and the lazily loaded model. No UI and no user-facing
//! text: failures are a `FailKind` the window words (rule 7).
//!
//! Results come back through a `crossbeam_channel` the caller polls on the
//! editor tick, like music generation: the window keeps `Rc` state that a
//! `Send` callback could not reach.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use clipforge_core::project::Quarter;
use clipforge_jobs::{
    CancellationToken, JobContext, JobError, JobHandle, Priority, Progress, Scheduler,
};
use clipforge_media::{Backends, Rotation, StillDecoder as _};
use clipforge_retouch::{Inpainter, Mask, Picture, RetouchError};
use crossbeam_channel::Sender;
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

/// What a removal job sends: any number of `Progress` (0..1, the four model
/// steps), then exactly one `Finished`.
#[derive(Debug)]
pub(crate) enum RemovalEvent {
    Progress(f32),
    Finished(RemovalOutcome),
}

/// Sends one final message, also when the job never runs (cancelled while
/// queued) or panics: `fallback(cancelled)` is sent from `Drop` then.
struct Once<T> {
    tx: Option<Sender<T>>,
    /// The job's own token, known once `submit` returned.
    token: Arc<OnceLock<CancellationToken>>,
    fallback: fn(bool) -> T,
}

impl<T> Once<T> {
    fn new(tx: Sender<T>, fallback: fn(bool) -> T) -> (Once<T>, Arc<OnceLock<CancellationToken>>) {
        let token = Arc::new(OnceLock::new());
        let once = Once {
            tx: Some(tx),
            token: Arc::clone(&token),
            fallback,
        };
        (once, token)
    }

    fn send(&mut self, message: T) {
        if let Some(tx) = self.tx.take() {
            let _ = tx.send(message);
        }
    }
}

impl<T> Drop for Once<T> {
    fn drop(&mut self) {
        let cancelled = self
            .token
            .get()
            .is_some_and(CancellationToken::is_cancelled);
        let message = (self.fallback)(cancelled);
        self.send(message);
    }
}

fn removal_fallback(cancelled: bool) -> RemovalEvent {
    RemovalEvent::Finished(if cancelled {
        RemovalOutcome::Cancelled
    } else {
        RemovalOutcome::Failed(FailKind::Model)
    })
}

/// `EmptyMask` (every stroke lies outside the picture) has no text of its
/// own: the window never starts a removal with nothing brushed, so it shows
/// the general model failure.
fn fail_kind(e: &RetouchError) -> FailKind {
    match e {
        RetouchError::ModelMissing => FailKind::ModelMissing,
        RetouchError::SizeMismatch => FailKind::Size,
        RetouchError::Write { .. } => FailKind::Save,
        _ => FailKind::Model,
    }
}

/// The brushed strokes at the picture's own size (upright, like the decode).
fn mask_for(req: &RemovalRequest, picture: &Picture) -> Mask {
    retouch_view::rasterise(&req.strokes, req.turn, picture.width, picture.height)
}

type LoadModel = Box<dyn FnOnce() -> Result<Arc<dyn Inpainter>, FailKind> + Send>;

/// The job body: model, decode (unless `base`), rasterise, remove.
fn run_removal(
    ctx: &JobContext,
    backends: &Backends,
    load: LoadModel,
    req: &RemovalRequest,
) -> RemovalOutcome {
    if ctx.check().is_err() {
        return RemovalOutcome::Cancelled;
    }
    let model = match load() {
        Ok(m) => m,
        Err(kind) => return RemovalOutcome::Failed(kind),
    };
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
    let mask = mask_for(req, &picture);
    match clipforge_retouch::remove(&picture, &mask, model.as_ref(), ctx) {
        Ok(p) => RemovalOutcome::Done(Arc::new(p)),
        Err(RetouchError::Cancelled) => RemovalOutcome::Cancelled,
        Err(e) => {
            warn!(error = %e, "object removal failed");
            RemovalOutcome::Failed(fail_kind(&e))
        }
    }
}

/// Loads the shared model, decodes `source` at full size with its file
/// orientation unless `base` is set, removes the brushed area, all in a
/// `Priority::Interactive` job "remove-objects" (nothing slow runs on the
/// caller's thread). Progress (0..1) and the outcome arrive on `events`.
pub(crate) fn submit_removal(
    scheduler: &Scheduler,
    backends: Arc<Backends>,
    req: RemovalRequest,
    events: Sender<RemovalEvent>,
) -> JobHandle {
    submit_removal_with(scheduler, backends, Box::new(shared_model), req, events)
}

fn submit_removal_with(
    scheduler: &Scheduler,
    backends: Arc<Backends>,
    load: LoadModel,
    req: RemovalRequest,
    events: Sender<RemovalEvent>,
) -> JobHandle {
    let (once, token) = Once::new(events.clone(), removal_fallback);
    let handle = scheduler.submit(Priority::Interactive, "remove-objects", move |ctx| {
        let mut once = once;
        let tap_tx = events;
        let tapped = ctx.with_progress_tap(Arc::new(move |p: &Progress| {
            if let Some(f) = p.fraction() {
                #[allow(clippy::cast_possible_truncation)]
                let _ = tap_tx.send(RemovalEvent::Progress(f as f32));
            }
        }));
        let outcome = run_removal(&tapped, &backends, load, &req);
        let result = match &outcome {
            RemovalOutcome::Done(_) => Ok(()),
            RemovalOutcome::Cancelled => Err(JobError::Cancelled),
            RemovalOutcome::Failed(k) => Err(JobError::Failed(format!("{k:?}"))),
        };
        once.send(RemovalEvent::Finished(outcome));
        result
    });
    let _ = token.set(handle.token.clone());
    handle
}

fn save_fallback(_cancelled: bool) -> Result<PathBuf, FailKind> {
    Err(FailKind::Save)
}

/// Writes the final picture as PNG under `dir` in a `Priority::Interactive`
/// job "save-cleaned"; the result arrives on `done` exactly once (a cancelled
/// or crashed save is `Err(Save)`).
pub(crate) fn submit_save(
    scheduler: &Scheduler,
    dir: PathBuf,
    picture: Arc<Picture>,
    done: Sender<Result<PathBuf, FailKind>>,
) -> JobHandle {
    let (once, token) = Once::new(done, save_fallback);
    let handle = scheduler.submit(Priority::Interactive, "save-cleaned", move |_| {
        let mut once = once;
        let result = clipforge_retouch::write_png(&picture, &dir).map_err(|e| {
            warn!(error = %e, "cannot store the cleaned picture");
            FailKind::Save
        });
        let ok = result.is_ok();
        once.send(result);
        if ok {
            Ok(())
        } else {
            Err(JobError::Failed("save".into()))
        }
    });
    let _ = token.set(handle.token.clone());
    handle
}

static MODEL: OnceLock<Mutex<Option<Arc<dyn Inpainter>>>> = OnceLock::new();

fn model_cell() -> &'static Mutex<Option<Arc<dyn Inpainter>>> {
    MODEL.get_or_init(|| Mutex::new(None))
}

/// The model, loaded on first use and shared by all windows. Loading can
/// take a moment: call it from a job, not the UI thread.
pub(crate) fn shared_model() -> Result<Arc<dyn Inpainter>, FailKind> {
    #[cfg(test)]
    if FORCE_MISSING.with(std::cell::Cell::get) {
        return Err(FailKind::ModelMissing);
    }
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

/// Whether a model is installed (or was installed by a test), without
/// loading it: cheap enough for the UI thread.
pub(crate) fn model_available() -> bool {
    #[cfg(test)]
    if FORCE_MISSING.with(std::cell::Cell::get) {
        return false;
    }
    let loaded = model_cell()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .is_some();
    loaded || clipforge_retouch::model_path().is_some()
}

#[cfg(test)]
thread_local! {
    /// Tests on this thread see no model at all (jobs run on the test thread).
    static FORCE_MISSING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Makes the model "missing" for the current test thread.
#[cfg(test)]
pub(crate) fn force_model_missing(missing: bool) {
    FORCE_MISSING.with(|c| c.set(missing));
}

#[cfg(test)]
pub(crate) fn set_test_model(model: Arc<dyn Inpainter>) {
    FORCE_MISSING.with(|c| c.set(false));
    *model_cell().lock().unwrap_or_else(PoisonError::into_inner) = Some(model);
}

/// Upright size of the picture (file orientation applied) without decoding it.
#[allow(dead_code)] // Part of the contract; the job reads the size itself.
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
    use clipforge_retouch::testing::FlatInpainter;
    use crossbeam_channel::{Receiver, unbounded};

    use super::*;
    use crate::test_support::{TestEnv, env, fixture};

    fn stroke() -> Vec<Stroke> {
        vec![Stroke {
            radius: 0.05,
            points: vec![(0.4, 0.4), (0.6, 0.6)],
        }]
    }

    fn request(name: &str, turn: Quarter) -> RemovalRequest {
        RemovalRequest {
            source: fixture(name),
            base: None,
            strokes: stroke(),
            turn,
        }
    }

    fn flat() -> LoadModel {
        Box::new(|| Ok(Arc::new(FlatInpainter) as Arc<dyn Inpainter>))
    }

    /// Submits, optionally cancels first, runs every job; returns the events.
    fn run(
        e: &TestEnv,
        load: LoadModel,
        req: RemovalRequest,
        cancel_first: bool,
    ) -> Vec<RemovalEvent> {
        let (tx, rx) = unbounded();
        let handle = submit_removal_with(&e.scheduler, Arc::new(e.backends.clone()), load, req, tx);
        if cancel_first {
            handle.cancel();
        }
        e.run_jobs();
        rx.try_iter().collect()
    }

    fn outcome(mut events: Vec<RemovalEvent>) -> RemovalOutcome {
        let Some(RemovalEvent::Finished(o)) = events.pop() else {
            panic!("the last event must be Finished");
        };
        assert!(
            events
                .iter()
                .all(|e| matches!(e, RemovalEvent::Progress(_))),
            "exactly one Finished: {events:?}"
        );
        o
    }

    #[test]
    fn removal_keeps_the_picture_size_and_reports_four_steps() {
        let e = env();
        let events = run(
            &e,
            flat(),
            request("photo_landscape.jpg", Quarter::None),
            false,
        );
        let steps: Vec<f32> = events
            .iter()
            .filter_map(|e| match e {
                RemovalEvent::Progress(f) => Some(*f),
                RemovalEvent::Finished(_) => None,
            })
            .collect();
        assert_eq!(steps, [0.25, 0.5, 0.75, 1.0]);
        let RemovalOutcome::Done(p) = outcome(events) else {
            panic!("not done");
        };
        let (w, h) = picture_size(&e.backends, &fixture("photo_landscape.jpg")).unwrap();
        assert_eq!((p.width, p.height), (w, h));
    }

    #[test]
    fn a_rotated_request_still_works_at_the_upright_size() {
        let e = env();
        let req = request("photo_portrait.png", Quarter::Cw90);
        let decoded = e.backends.decode_scaled(&req.source, u32::MAX).unwrap();
        let picture = Picture {
            width: decoded.width,
            height: decoded.height,
            rgba: decoded.rgba,
        };
        let mask = mask_for(&req, &picture);
        assert_eq!((mask.width, mask.height), (picture.width, picture.height));
        assert!(mask.data.iter().any(|&b| b > 0));
        let RemovalOutcome::Done(p) = outcome(run(&e, flat(), req, false)) else {
            panic!("not done");
        };
        assert_eq!((p.width, p.height), (picture.width, picture.height));
    }

    #[test]
    fn a_base_is_used_without_decoding_the_source() {
        let e = env();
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
        let RemovalOutcome::Done(p) = outcome(run(&e, flat(), req, false)) else {
            panic!("not done");
        };
        assert_eq!((p.width, p.height), (100, 80));
    }

    #[test]
    fn cancelled_before_running_reports_cancelled_once() {
        let e = env();
        let events = run(
            &e,
            flat(),
            request("photo_landscape.jpg", Quarter::None),
            true,
        );
        assert!(matches!(outcome(events), RemovalOutcome::Cancelled));
        assert!(!e.dirs.data.join(CLEANED_FOLDER).exists());
    }

    struct CancelsItself(Arc<OnceLock<CancellationToken>>);
    impl Inpainter for CancelsItself {
        fn size(&self) -> u32 {
            64
        }
        fn inpaint(&self, image: &Picture, mask: &Mask) -> Result<Picture, RetouchError> {
            if let Some(t) = self.0.get() {
                t.cancel();
            }
            FlatInpainter.inpaint(image, mask)
        }
    }

    #[test]
    fn cancelled_while_running_reports_cancelled_once() {
        let e = env();
        let token = Arc::new(OnceLock::new());
        let model = Arc::new(CancelsItself(Arc::clone(&token)));
        let (tx, rx) = unbounded();
        let load: LoadModel = Box::new(move || Ok(model as Arc<dyn Inpainter>));
        let handle = submit_removal_with(
            &e.scheduler,
            Arc::new(e.backends.clone()),
            load,
            request("photo_landscape.jpg", Quarter::None),
            tx,
        );
        let _ = token.set(handle.token.clone());
        e.run_jobs();
        let events: Vec<_> = rx.try_iter().collect();
        assert!(matches!(outcome(events), RemovalOutcome::Cancelled));
    }

    struct Panics;
    impl Inpainter for Panics {
        fn size(&self) -> u32 {
            64
        }
        fn inpaint(&self, _: &Picture, _: &Mask) -> Result<Picture, RetouchError> {
            panic!("model crashed");
        }
    }

    #[test]
    fn a_panicking_model_fails_exactly_once() {
        let e = env();
        let load: LoadModel = Box::new(|| Ok(Arc::new(Panics) as Arc<dyn Inpainter>));
        let events = run(
            &e,
            load,
            request("photo_landscape.jpg", Quarter::None),
            false,
        );
        assert!(matches!(
            outcome(events),
            RemovalOutcome::Failed(FailKind::Model)
        ));
    }

    #[test]
    fn a_missing_model_fails_inside_the_job() {
        let e = env();
        let load: LoadModel = Box::new(|| Err(FailKind::ModelMissing));
        let events = run(
            &e,
            load,
            request("photo_landscape.jpg", Quarter::None),
            false,
        );
        assert!(matches!(
            outcome(events),
            RemovalOutcome::Failed(FailKind::ModelMissing)
        ));
    }

    #[test]
    fn a_broken_file_is_unreadable_and_never_reaches_full_progress() {
        let e = env();
        let events = run(
            &e,
            flat(),
            request("broken_truncated.jpg", Quarter::None),
            false,
        );
        assert!(
            !events
                .iter()
                .any(|e| matches!(e, RemovalEvent::Progress(_)))
        );
        assert!(matches!(
            outcome(events),
            RemovalOutcome::Failed(FailKind::Unreadable)
        ));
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

    fn tiny() -> Arc<Picture> {
        Arc::new(Picture {
            width: 4,
            height: 3,
            rgba: vec![9; 48],
        })
    }

    fn save(e: &TestEnv, dir: PathBuf, cancel: bool) -> Receiver<Result<PathBuf, FailKind>> {
        let (tx, rx) = unbounded();
        let handle = submit_save(&e.scheduler, dir, tiny(), tx);
        if cancel {
            handle.cancel();
        }
        e.run_jobs();
        rx
    }

    #[test]
    fn save_writes_one_png_under_the_folder() {
        let e = env();
        let dir = e.dirs.data.join(CLEANED_FOLDER);
        let rx = save(&e, dir.clone(), false);
        let path = rx.try_recv().unwrap().unwrap();
        assert!(rx.try_recv().is_err());
        assert_eq!(path.parent().unwrap(), dir);
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
    }

    #[test]
    fn save_failure_is_a_save_error() {
        let e = env();
        let blocker = e.dirs.data.join("file");
        std::fs::write(&blocker, b"x").unwrap();
        let rx = save(&e, blocker.join("cleaned"), false);
        assert_eq!(rx.try_recv().unwrap(), Err(FailKind::Save));
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn a_save_cancelled_while_queued_still_answers_once() {
        let e = env();
        let dir = e.dirs.data.join(CLEANED_FOLDER);
        let rx = save(&e, dir.clone(), true);
        assert_eq!(rx.try_recv().unwrap(), Err(FailKind::Save));
        assert!(rx.try_recv().is_err());
        assert!(!dir.exists());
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
