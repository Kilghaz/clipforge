//! The "Remove objects" window (#28): brush over what should go, remove it
//! in a background job, keep or retry the result, several passes, and write
//! the cleaned photo when the window closes. Part of `library_ui`; works on
//! the same `Inner`. The state machine is `retouch_view::Session`; the job
//! is `retouch_run`.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use clipforge_core::MediaId;
use clipforge_core::project::Quarter;
use clipforge_jobs::{JobHandle, JobOutcome, Priority};
use clipforge_library::{CloudState, MediaRecord, ProbeState, ThumbLevel};
use clipforge_media::{Backends, MediaKind};
use clipforge_retouch::Picture;
use crossbeam_channel::{Receiver, Sender, unbounded};
use slint::{ComponentHandle, Rgba8Pixel, SharedPixelBuffer};
use tracing::warn;

use super::Inner;
use crate::reentry::run_or_defer;
use crate::retouch_run::{
    CLEANED_FOLDER, RemovalEvent, RemovalOutcome, RemovalRequest, model_available, submit_removal,
    submit_save,
};
use crate::retouch_view::{BRUSH_MAX, BRUSH_MIN, FailKind, Phase, Session};
use crate::ui::RetouchWindow;

/// The longer side of the picture the window shows for a result.
const PREVIEW_SIDE: u32 = 1280;

/// What the window needs from the app, set once at start.
#[derive(Clone)]
pub(super) struct RetouchEnv {
    pub(super) backends: Arc<Backends>,
    /// `<data>/cleaned`.
    pub(super) cleaned_dir: PathBuf,
}

/// The photo being cleaned in the window.
pub(super) struct RetouchEdit {
    id: MediaId,
    /// The file the passes start from (the photo, or its cleaned file).
    source: PathBuf,
    turn: Quarter,
    session: Session,
    /// The last kept pass (the next pass starts on it).
    base: Option<Arc<Picture>>,
    /// The finished, not yet kept pass.
    result: Option<Arc<Picture>>,
    /// What the base looks like in the window.
    base_image: slint::Image,
    /// The model file is missing: nothing can be removed.
    model_missing: bool,
    /// Waiting for the 1280 px preview thumbnail of the photo.
    waiting: bool,
    run: Option<(Receiver<RemovalEvent>, JobHandle)>,
    save: Option<Receiver<Result<PathBuf, FailKind>>>,
    /// Pass counter: a downscaled result of an older pass is ignored.
    pass: u64,
    preview_tx: Sender<(u64, Picture)>,
    preview_rx: Receiver<(u64, Picture)>,
    preview_image: Option<slint::Image>,
    /// Keep was pressed before the result's picture was ready.
    keep_pending: bool,
    /// The strokes changed: draw the overlay again on the next tick.
    overlay_dirty: bool,
}

/// The number the window uses for a failure.
fn fail_index(k: FailKind) -> i32 {
    match k {
        FailKind::Unreadable => 0,
        FailKind::Model => 1,
        FailKind::ModelMissing => 2,
        FailKind::Size => 3,
        FailKind::Save => 4,
    }
}

/// A photo can be cleaned when its probe finished and it is on disk.
pub(super) fn can_retouch(r: &MediaRecord) -> bool {
    r.kind == MediaKind::Photo
        && r.probe == ProbeState::Done
        && r.cloud_state != CloudState::Placeholder
}

fn to_image(p: &Picture) -> slint::Image {
    slint::Image::from_rgba8(SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(
        &p.rgba, p.width, p.height,
    ))
}

/// The result as the window shows it: at most `PREVIEW_SIDE` on the longer
/// side, turned like the photo is in the library.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn preview_picture(p: &Picture, turn: Quarter) -> Option<Picture> {
    let img = image::RgbaImage::from_raw(p.width, p.height, p.rgba.clone())?;
    let long = p.width.max(p.height);
    let img = if long > PREVIEW_SIDE {
        let scale = f64::from(PREVIEW_SIDE) / f64::from(long);
        let w = (f64::from(p.width) * scale).round().max(1.0) as u32;
        let h = (f64::from(p.height) * scale).round().max(1.0) as u32;
        image::imageops::resize(&img, w, h, image::imageops::FilterType::Triangle)
    } else {
        img
    };
    let img = match turn {
        Quarter::None => img,
        Quarter::Cw90 => image::imageops::rotate90(&img),
        Quarter::Cw180 => image::imageops::rotate180(&img),
        Quarter::Cw270 => image::imageops::rotate270(&img),
    };
    let (width, height) = img.dimensions();
    Some(Picture {
        width,
        height,
        rgba: img.into_raw(),
    })
}

/// The strokes as a white picture whose alpha is the mask; the window tints it.
fn overlay_image(session: &Session, width: u32, height: u32) -> slint::Image {
    if session.strokes().is_empty() || width == 0 || height == 0 {
        return slint::Image::default();
    }
    let mask = crate::retouch_view::overlay_mask(session.strokes(), width, height);
    let mut buf = SharedPixelBuffer::<Rgba8Pixel>::new(width, height);
    for (px, a) in buf.make_mut_slice().iter_mut().zip(&mask.data) {
        *px = Rgba8Pixel {
            r: 255,
            g: 255,
            b: 255,
            a: *a,
        };
    }
    slint::Image::from_rgba8(buf)
}

/// The window, created hidden at start; its callbacks reach the controller.
pub(super) fn create_window(
    inner: &std::rc::Rc<std::cell::RefCell<Inner>>,
) -> Option<RetouchWindow> {
    use std::rc::Rc;
    let w = RetouchWindow::new()
        .inspect_err(|e| warn!(error = %e, "cannot create the remove objects window"))
        .ok()?;
    w.set_brush_min(BRUSH_MIN);
    w.set_brush_max(BRUSH_MAX);
    macro_rules! on {
        ($setter:ident, |$i:ident $(, $arg:ident)*| $body:expr) => {{
            let t = Rc::clone(inner);
            w.$setter(move |$($arg),*| run_or_defer(&t, move |$i| $body));
        }};
    }
    on!(on_retouch_pointer, |i, kind, x, y| i
        .retouch_pointer(kind, x, y));
    on!(on_brush_changed, |i, v| i.retouch_brush(v));
    on!(on_brush_scaled, |i, f| i.retouch_scale_brush(f));
    on!(on_undo_stroke, |i| i.retouch_undo());
    on!(on_clear, |i| i.retouch_clear());
    on!(on_remove, |i| i.retouch_remove());
    on!(on_keep, |i| i.retouch_keep());
    on!(on_try_again, |i| i.retouch_try_again());
    on!(on_cancel, |i| i.retouch_cancel());
    on!(on_done, |i| i.retouch_close());
    on!(on_dismiss_failure, |i| i.retouch_dismiss());
    let t = Rc::clone(inner);
    w.window().on_close_requested(move || {
        // The title bar's close works like Done; the controller hides the
        // window itself (after saving, when there is something to save).
        run_or_defer(&t, |i| i.retouch_close());
        slint::CloseRequestResponse::KeepWindowShown
    });
    Some(w)
}

impl Inner {
    /// Opens the window for the photo `id` (the picture shown is its current
    /// one: a cleaned photo is cleaned further).
    pub(super) fn open_retouch_for(&mut self, id: MediaId) {
        if self.retouch.is_some() {
            return;
        }
        let Ok(record) = self.library.catalogue().get(id) else {
            return;
        };
        if !can_retouch(&record) || self.retouch_env.is_none() {
            return;
        }
        let Some(w) = self
            .retouch_window
            .as_ref()
            .map(ComponentHandle::clone_strong)
        else {
            return;
        };
        let turn = crate::editor_view::quarter_of(record.extra_rotation());
        let (preview_tx, preview_rx) = unbounded();
        let mut edit = RetouchEdit {
            id,
            source: record.picture_path().to_path_buf(),
            turn,
            session: Session::new(turn),
            base: None,
            result: None,
            base_image: slint::Image::default(),
            model_missing: !model_available(),
            waiting: false,
            run: None,
            save: None,
            pass: 0,
            preview_tx,
            preview_rx,
            preview_image: None,
            keep_pending: false,
            overlay_dirty: false,
        };
        match self
            .library
            .request_thumb(id, ThumbLevel::Preview, Priority::Interactive)
            .and_then(|p| super::crop::load_turned(&p, turn))
        {
            Some((img, ..)) => edit.base_image = img,
            None => {
                edit.waiting = true;
                edit.base_image = self.images.get(&id).cloned().unwrap_or_default();
            }
        }
        w.set_image(edit.base_image.clone());
        w.set_overlay(slint::Image::default());
        self.retouch = Some(edit);
        self.sync_retouch();
        if let Err(e) = w.show() {
            warn!(error = %e, "cannot show the remove objects window");
            self.retouch = None;
            return;
        }
        crate::window_chrome::dark_title_bar(w.window());
        if let Some(main) = self.window.upgrade() {
            crate::window_chrome::keep_above_main(w.window(), main.window());
        }
    }

    /// The preview thumbnail arrived while the window waits for it.
    pub(super) fn retouch_preview_ready(&mut self, id: MediaId, path: &Path) {
        let Some(edit) = self.retouch.as_mut().filter(|e| e.id == id && e.waiting) else {
            return;
        };
        edit.waiting = false;
        if edit.session.kept > 0 {
            return;
        }
        if let Some((img, ..)) = super::crop::load_turned(path, edit.turn) {
            edit.base_image = img;
            edit.overlay_dirty = true;
            if edit.session.phase != Phase::Preview {
                self.sync_retouch();
            }
        }
    }

    /// Pushes the session to the window.
    fn sync_retouch(&self) {
        let (Some(e), Some(w)) = (self.retouch.as_ref(), self.retouch_window.as_ref()) else {
            return;
        };
        let (phase, fail) = match &e.session.phase {
            Phase::Brushing if e.model_missing => (4, Some(FailKind::ModelMissing)),
            Phase::Brushing => (0, None),
            Phase::Running { .. } => (1, None),
            Phase::Preview => (2, None),
            Phase::Saving => (3, None),
            Phase::Failed(k) => (4, Some(*k)),
        };
        w.set_phase(phase);
        w.set_fail_kind(fail.map_or(-1, fail_index));
        if let Phase::Running { progress } = e.session.phase {
            w.set_progress(progress);
        }
        w.set_brush(e.session.brush);
        w.set_has_strokes(!e.session.strokes().is_empty());
        w.set_can_remove(
            !e.model_missing
                && match e.session.phase {
                    Phase::Brushing => e.session.can_remove(),
                    Phase::Failed(_) => !e.session.strokes().is_empty(),
                    _ => false,
                },
        );
        let size = e.base_image.size();
        w.set_has_image(size.width > 0 && size.height > 0);
        #[allow(clippy::cast_precision_loss)]
        w.set_aspect(size.width.max(1) as f32 / size.height.max(1) as f32);
        if e.session.phase != Phase::Preview || e.preview_image.is_none() {
            w.set_image(e.base_image.clone());
        }
    }

    /// Draws the overlay again when the strokes changed (at most once per
    /// tick, so at most 25 times a second).
    fn render_overlay(&mut self) {
        let (Some(e), Some(w)) = (self.retouch.as_mut(), self.retouch_window.as_ref()) else {
            return;
        };
        if !e.overlay_dirty {
            return;
        }
        e.overlay_dirty = false;
        let size = e.base_image.size();
        w.set_overlay(overlay_image(&e.session, size.width, size.height));
    }

    /// Pointer in the canvas: kind 0 down, 1 move, 2 up, 3 hover; positions
    /// are fractions of the shown photo.
    pub(super) fn retouch_pointer(&mut self, kind: i32, x: f32, y: f32) {
        let Some(e) = self.retouch.as_mut() else {
            return;
        };
        if e.model_missing {
            return;
        }
        match kind {
            0 => {
                if matches!(e.session.phase, Phase::Failed(_)) {
                    e.session.dismiss_failure();
                }
                e.session.begin_stroke(x, y);
            }
            1 => e.session.extend_stroke(x, y),
            2 => {
                e.session.extend_stroke(x, y);
                e.session.end_stroke();
            }
            _ => return,
        }
        e.overlay_dirty = true;
        self.sync_retouch();
    }

    pub(super) fn retouch_brush(&mut self, v: f32) {
        if let Some(e) = self.retouch.as_mut() {
            e.session.set_brush(v);
        }
    }

    pub(super) fn retouch_scale_brush(&mut self, factor: f32) {
        let Some(e) = self.retouch.as_mut() else {
            return;
        };
        let b = e.session.brush * factor;
        e.session.set_brush(b);
        self.sync_retouch();
    }

    pub(super) fn retouch_undo(&mut self) {
        if let Some(e) = self.retouch.as_mut() {
            if matches!(e.session.phase, Phase::Failed(_)) {
                e.session.dismiss_failure();
            }
            e.session.undo_stroke();
            e.overlay_dirty = true;
        }
        self.sync_retouch();
    }

    pub(super) fn retouch_clear(&mut self) {
        if let Some(e) = self.retouch.as_mut() {
            if matches!(e.session.phase, Phase::Failed(_)) {
                e.session.dismiss_failure();
            }
            e.session.clear_strokes();
            e.overlay_dirty = true;
        }
        self.sync_retouch();
    }

    pub(super) fn retouch_dismiss(&mut self) {
        if let Some(e) = self.retouch.as_mut() {
            e.session.dismiss_failure();
        }
        self.sync_retouch();
    }

    /// Remove: a background job on the strokes, on the last kept pass.
    pub(super) fn retouch_remove(&mut self) {
        let Some(env) = self.retouch_env.clone() else {
            return;
        };
        let Some(e) = self.retouch.as_mut() else {
            return;
        };
        if e.model_missing {
            return;
        }
        if matches!(e.session.phase, Phase::Failed(_)) {
            e.session.dismiss_failure();
        }
        if !e.session.can_remove() {
            self.sync_retouch();
            return;
        }
        e.session.start();
        let (tx, rx) = unbounded();
        let req = RemovalRequest {
            source: e.source.clone(),
            base: e.base.clone(),
            strokes: e.session.strokes().to_vec(),
            turn: e.session.turn,
        };
        let handle = submit_removal(self.library.scheduler(), env.backends, req, tx);
        e.run = Some((rx, handle));
        self.sync_retouch();
    }

    /// Cancel while a removal runs: back to brushing, nothing is kept.
    pub(super) fn retouch_cancel(&mut self) {
        if let Some(e) = self.retouch.as_mut() {
            e.cancel_run();
        }
        self.sync_retouch();
    }

    pub(super) fn retouch_keep(&mut self) {
        let Some(e) = self.retouch.as_mut() else {
            return;
        };
        if e.session.phase != Phase::Preview {
            return;
        }
        e.session.keep();
        e.base = e.result.take();
        match e.preview_image.take() {
            Some(img) => e.base_image = img,
            None => e.keep_pending = true,
        }
        e.overlay_dirty = true;
        self.sync_retouch();
    }

    pub(super) fn retouch_try_again(&mut self) {
        let Some(e) = self.retouch.as_mut() else {
            return;
        };
        e.session.try_again();
        e.result = None;
        e.preview_image = None;
        e.pass += 1;
        e.overlay_dirty = true;
        self.sync_retouch();
    }

    /// Done, Esc, Cmd/Ctrl+W and the title bar's close: a running removal is
    /// cancelled, kept passes are written, then the window goes.
    pub(super) fn retouch_close(&mut self) {
        let Some(e) = self.retouch.as_mut() else {
            return;
        };
        if e.session.phase == Phase::Saving {
            return;
        }
        e.cancel_run();
        e.result = None;
        e.pass += 1;
        if !e.session.has_changes() {
            self.retouch_hide();
            return;
        }
        let (Some(env), Some(base)) = (self.retouch_env.clone(), e.base.clone()) else {
            self.retouch_hide();
            return;
        };
        e.session.saving();
        let (tx, rx) = unbounded();
        submit_save(self.library.scheduler(), env.cleaned_dir, base, tx);
        e.save = Some(rx);
        self.sync_retouch();
    }

    fn retouch_hide(&mut self) {
        self.retouch = None;
        let Some(w) = self
            .retouch_window
            .as_ref()
            .map(ComponentHandle::clone_strong)
        else {
            return;
        };
        if let Some(main) = self.window.upgrade() {
            crate::window_chrome::release_from_main(w.window(), main.window());
        }
        let _ = w.hide();
        w.set_image(slint::Image::default());
        w.set_overlay(slint::Image::default());
    }

    /// The window's part of the tick: job results, results' pictures, overlay.
    pub(super) fn pump_retouch(&mut self) {
        self.pump_retouch_run();
        self.pump_retouch_previews();
        self.pump_retouch_save();
        self.render_overlay();
    }

    fn pump_retouch_run(&mut self) {
        let Some(e) = self.retouch.as_mut() else {
            return;
        };
        let Some((rx, _)) = e.run.as_ref() else {
            return;
        };
        let events: Vec<RemovalEvent> = rx.try_iter().collect();
        let mut changed = false;
        for ev in events {
            changed = true;
            match ev {
                RemovalEvent::Progress(f) => e.session.progress(f),
                RemovalEvent::Finished(outcome) => {
                    e.run = None;
                    match outcome {
                        RemovalOutcome::Done(pic) => {
                            e.session.finished(Ok(()));
                            e.pass += 1;
                            e.result = Some(Arc::clone(&pic));
                            e.preview_image = None;
                            let (tx, pass, turn) = (e.preview_tx.clone(), e.pass, e.turn);
                            self.library.scheduler().submit(
                                Priority::Interactive,
                                "retouch-preview",
                                move |_| -> JobOutcome {
                                    if let Some(small) = preview_picture(&pic, turn) {
                                        let _ = tx.send((pass, small));
                                    }
                                    Ok(())
                                },
                            );
                        }
                        RemovalOutcome::Cancelled => e.session.finished(Err(None)),
                        RemovalOutcome::Failed(k) => e.session.finished(Err(Some(k))),
                    }
                    break;
                }
            }
        }
        if changed {
            self.sync_retouch();
        }
    }

    fn pump_retouch_previews(&mut self) {
        let Some(e) = self.retouch.as_mut() else {
            return;
        };
        let arrived: Vec<(u64, Picture)> = e.preview_rx.try_iter().collect();
        let mut changed = false;
        for (pass, pic) in arrived {
            if pass != e.pass {
                continue;
            }
            let img = to_image(&pic);
            if let Some(w) = self.retouch_window.as_ref() {
                w.set_image(img.clone());
            }
            if e.keep_pending {
                e.keep_pending = false;
                e.base_image = img;
                changed = true;
            } else {
                e.preview_image = Some(img);
            }
        }
        if changed {
            self.sync_retouch();
        }
    }

    fn pump_retouch_save(&mut self) {
        let Some(e) = self.retouch.as_mut() else {
            return;
        };
        let Some(rx) = e.save.as_ref() else {
            return;
        };
        let Ok(result) = rx.try_recv() else {
            return;
        };
        e.save = None;
        let id = e.id;
        let stored = result.and_then(|path| {
            self.library.set_cleaned(&[id], Some(&path)).map_err(|err| {
                warn!(error = %err, "cannot record the cleaned photo");
                FailKind::Save
            })
        });
        match stored {
            Ok(()) => {
                self.retouch_hide();
                self.fixed(&[id]);
                self.refresh();
            }
            Err(k) => {
                if let Some(e) = self.retouch.as_mut() {
                    e.session.save_failed(k);
                }
                self.sync_retouch();
            }
        }
    }

    /// "Restore original": the cleaned file goes away from these photos.
    #[allow(dead_code)] // Reached through the controller (ST-31).
    pub(super) fn restore_original(&mut self, ids: &[MediaId]) {
        if let Err(e) = self.library.set_cleaned(ids, None) {
            warn!(error = %e, "cannot restore the original photos");
            return;
        }
        self.fixed(ids);
        self.refresh();
    }
}

impl RetouchEdit {
    /// Stops a running removal; no result of it will be looked at.
    fn cancel_run(&mut self) {
        if let Some((_, handle)) = self.run.take() {
            handle.cancel();
        }
        self.session.finished(Err(None));
    }
}

/// The folder cleaned photos are written to.
pub(super) fn cleaned_dir(data: &Path) -> PathBuf {
    data.join(CLEANED_FOLDER)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::panic)]
    use std::cell::Cell;
    use std::rc::Rc;

    use clipforge_retouch::testing::FlatInpainter;

    use super::*;
    use crate::retouch_run::set_test_model;
    use crate::test_support::{TestEnv, env};

    struct Fixture {
        env: TestEnv,
        id: MediaId,
        c: crate::library_ui::LibraryController,
        fixed: Rc<Cell<u32>>,
    }

    fn fixture(with_model: bool) -> Fixture {
        if with_model {
            set_test_model(Arc::new(FlatInpainter));
        }
        let env = env();
        let id = env.import(&["photo_landscape.jpg"], None)[0];
        let c = env.library_controller();
        let fixed = Rc::new(Cell::new(0));
        let f = Rc::clone(&fixed);
        c.connect_media_fixed(Rc::new(move |_| f.set(f.get() + 1)));
        c.inner.borrow_mut().refresh();
        Fixture { env, id, c, fixed }
    }

    impl Fixture {
        fn open(&self) {
            self.c.inner.borrow_mut().open_retouch_for(self.id);
        }

        fn window(&self) -> RetouchWindow {
            self.c
                .inner
                .borrow()
                .retouch_window
                .as_ref()
                .unwrap()
                .clone_strong()
        }

        fn inner(&self, f: impl FnOnce(&mut Inner)) {
            f(&mut self.c.inner.borrow_mut());
        }

        fn brush(&self) {
            self.inner(|i| {
                i.retouch_pointer(0, 0.3, 0.3);
                i.retouch_pointer(1, 0.5, 0.4);
                i.retouch_pointer(2, 0.6, 0.5);
            });
        }

        /// Runs the queued jobs and the tick's polling until nothing moves.
        fn settle(&self) {
            for _ in 0..4 {
                self.env.run_jobs();
                self.inner(Inner::pump_retouch);
            }
        }

        fn phase(&self) -> i32 {
            self.window().get_phase()
        }

        fn cleaned_files(&self) -> usize {
            std::fs::read_dir(self.env.dirs.data.join("cleaned"))
                .map_or(0, |d| d.filter_map(Result::ok).count())
        }

        fn stored(&self) -> Option<PathBuf> {
            self.env
                .library
                .catalogue()
                .get(self.id)
                .unwrap()
                .organise
                .cleaned
        }
    }

    #[test]
    fn opening_shows_the_brushing_controls() {
        let f = fixture(true);
        f.open();
        f.env.run_jobs();
        f.inner(|i| {
            i.pump_events();
            i.pump_retouch();
        });
        let w = f.window();
        assert!(w.window().is_visible());
        assert_eq!(w.get_phase(), 0);
        assert!(!w.get_can_remove());
        assert!(w.get_has_image());
        assert_eq!(w.get_fail_kind(), -1);
    }

    #[test]
    fn brushing_enables_remove_and_clear() {
        let f = fixture(true);
        f.open();
        f.brush();
        let w = f.window();
        assert!(w.get_can_remove());
        assert!(w.get_has_strokes());
        f.inner(Inner::retouch_clear);
        assert!(!f.window().get_can_remove());
    }

    #[test]
    fn remove_runs_then_previews_and_keep_chains_the_next_pass() {
        let f = fixture(true);
        f.open();
        f.brush();
        f.inner(Inner::retouch_remove);
        assert_eq!(f.phase(), 1);
        f.settle();
        assert_eq!(f.phase(), 2, "preview after the job");
        f.inner(Inner::retouch_keep);
        assert_eq!(f.phase(), 0);
        assert!(!f.window().get_has_strokes(), "keep clears the strokes");
        f.inner(|i| assert!(i.retouch.as_ref().unwrap().base.is_some()));
        f.brush();
        f.inner(Inner::retouch_remove);
        f.settle();
        assert_eq!(f.phase(), 2);
    }

    #[test]
    fn try_again_keeps_the_strokes() {
        let f = fixture(true);
        f.open();
        f.brush();
        f.inner(Inner::retouch_remove);
        f.settle();
        f.inner(Inner::retouch_try_again);
        assert_eq!(f.phase(), 0);
        assert!(f.window().get_has_strokes());
        assert!(f.window().get_can_remove());
    }

    #[test]
    fn cancel_while_running_goes_back_and_writes_nothing() {
        let f = fixture(true);
        f.open();
        f.brush();
        f.inner(Inner::retouch_remove);
        f.inner(Inner::retouch_cancel);
        assert_eq!(f.phase(), 0);
        f.settle();
        assert_eq!(f.phase(), 0, "the cancelled job's result is ignored");
        f.inner(Inner::retouch_close);
        assert!(!f.window().window().is_visible());
        assert_eq!(f.cleaned_files(), 0);
        assert!(f.stored().is_none());
        assert_eq!(f.fixed.get(), 0);
    }

    #[test]
    fn closing_after_keep_writes_one_png_and_one_fix() {
        let f = fixture(true);
        f.open();
        f.brush();
        f.inner(Inner::retouch_remove);
        f.settle();
        f.inner(Inner::retouch_keep);
        f.inner(Inner::retouch_close);
        assert_eq!(f.phase(), 3, "saving");
        f.settle();
        assert!(!f.window().window().is_visible());
        assert_eq!(f.cleaned_files(), 1);
        let stored = f.stored().unwrap();
        assert!(stored.is_file());
        assert_eq!(f.fixed.get(), 1);
    }

    #[test]
    fn closing_without_keep_writes_nothing() {
        let f = fixture(true);
        f.open();
        f.brush();
        f.inner(Inner::retouch_remove);
        f.settle();
        assert_eq!(f.phase(), 2);
        f.inner(Inner::retouch_close);
        f.settle();
        assert!(!f.window().window().is_visible());
        assert_eq!(f.cleaned_files(), 0);
        assert!(f.stored().is_none());
        assert_eq!(f.fixed.get(), 0);
    }

    #[test]
    fn a_failed_save_stays_open_and_can_be_retried() {
        let f = fixture(true);
        f.open();
        f.brush();
        f.inner(Inner::retouch_remove);
        f.settle();
        f.inner(Inner::retouch_keep);
        // A file where the folder should be: the save cannot succeed.
        std::fs::write(f.env.dirs.data.join("cleaned"), b"x").unwrap();
        f.inner(Inner::retouch_close);
        f.settle();
        let w = f.window();
        assert!(w.window().is_visible());
        assert_eq!(w.get_phase(), 4);
        assert_eq!(w.get_fail_kind(), 4);
        assert!(f.stored().is_none());
    }

    #[test]
    fn an_unreadable_photo_fails_with_a_message() {
        let f = fixture(true);
        let path = f.env.library.catalogue().get(f.id).unwrap().path;
        f.open();
        std::fs::write(path, b"not a photo").unwrap();
        f.brush();
        f.inner(Inner::retouch_remove);
        f.settle();
        let w = f.window();
        assert_eq!(w.get_phase(), 4);
        assert_eq!(w.get_fail_kind(), 0);
        assert_eq!(w.get_fail_text(), "This photo could not be read.");
        assert!(w.get_can_remove(), "the strokes stay, Remove is possible");
    }

    #[test]
    fn without_a_model_remove_is_disabled() {
        // Tests run without an installed model unless `set_test_model` ran
        // in this process; nextest runs each test in its own.
        if crate::retouch_run::model_available() {
            return;
        }
        let f = fixture(false);
        f.open();
        f.brush();
        let w = f.window();
        assert_eq!(w.get_fail_kind(), 2);
        assert_eq!(w.get_phase(), 4);
        assert!(!w.get_can_remove());
        assert!(!w.get_has_strokes(), "no brushing without a model");
    }

    #[test]
    fn only_finished_photos_open() {
        let f = fixture(true);
        let video = f.env.import(&["video_sdr_h264.mp4"], None)[0];
        f.inner(|i| i.open_retouch_for(video));
        assert!(!f.window().window().is_visible());
        let rec = f.env.library.catalogue().get(video).unwrap();
        assert!(!crate::library_ui::LibraryController::can_retouch(&rec));
        let rec = f.env.library.catalogue().get(f.id).unwrap();
        assert!(crate::library_ui::LibraryController::can_retouch(&rec));
    }

    #[test]
    fn restore_original_clears_the_cleaned_file_in_one_fix() {
        let f = fixture(true);
        f.open();
        f.brush();
        f.inner(Inner::retouch_remove);
        f.settle();
        f.inner(Inner::retouch_keep);
        f.inner(Inner::retouch_close);
        f.settle();
        assert!(f.stored().is_some());
        f.c.restore_original(&[f.id]);
        assert!(f.stored().is_none());
        assert_eq!(f.fixed.get(), 2);
    }

    #[test]
    fn brush_keys_scale_within_limits() {
        let f = fixture(true);
        f.open();
        let before = f.window().get_brush();
        f.inner(|i| i.retouch_scale_brush(1.25));
        assert!(f.window().get_brush() > before);
        for _ in 0..60 {
            f.inner(|i| i.retouch_scale_brush(0.8));
        }
        assert!((f.window().get_brush() - BRUSH_MIN).abs() < 1e-6);
    }

    #[test]
    fn undo_takes_the_last_stroke_back() {
        let f = fixture(true);
        f.open();
        f.brush();
        f.inner(Inner::retouch_undo);
        assert!(!f.window().get_has_strokes());
    }
}
