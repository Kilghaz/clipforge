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

/// The longer side of the overlay picture; the canvas scales it up.
const OVERLAY_SIDE: u32 = 640;

/// Pictures a background job hands to the window.
enum Loaded {
    /// The photo's preview thumbnail, turned like the library shows it.
    Base(Picture),
    /// The downscaled, turned result of the pass with this number.
    Result(u64, Picture),
}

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
    preview_tx: Sender<Loaded>,
    preview_rx: Receiver<Loaded>,
    preview_image: Option<slint::Image>,
    /// Keep was pressed before the picture of this pass was ready.
    keep_pending: Option<u64>,
    /// The strokes changed: draw the overlay again on the next tick.
    overlay_dirty: bool,
    /// How often the overlay was drawn (tests).
    overlay_draws: u32,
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

/// Turns a picture by the library's quarter turn.
fn turned(img: image::RgbaImage, turn: Quarter) -> Picture {
    let img = match turn {
        Quarter::None => img,
        Quarter::Cw90 => image::imageops::rotate90(&img),
        Quarter::Cw180 => image::imageops::rotate180(&img),
        Quarter::Cw270 => image::imageops::rotate270(&img),
    };
    let (width, height) = img.dimensions();
    Picture {
        width,
        height,
        rgba: img.into_raw(),
    }
}

/// The result as the window shows it: at most `PREVIEW_SIDE` on the longer
/// side, turned like the photo is in the library. Works on the borrowed
/// buffer (no copy of a full-size picture).
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn preview_picture(p: &Picture, turn: Quarter) -> Option<Picture> {
    let long = p.width.max(p.height);
    let img = if long > PREVIEW_SIDE {
        let src =
            image::ImageBuffer::<image::Rgba<u8>, &[u8]>::from_raw(p.width, p.height, &p.rgba[..])?;
        let scale = f64::from(PREVIEW_SIDE) / f64::from(long);
        let w = (f64::from(p.width) * scale).round().max(1.0) as u32;
        let h = (f64::from(p.height) * scale).round().max(1.0) as u32;
        image::imageops::resize(&src, w, h, image::imageops::FilterType::Triangle)
    } else {
        image::RgbaImage::from_raw(p.width, p.height, p.rgba.clone())?
    };
    Some(turned(img, turn))
}

/// A picture file decoded and turned (for the preview thumbnail).
fn decode_turned(path: &Path, turn: Quarter) -> Option<Picture> {
    let img = image::open(path).ok()?.into_rgba8();
    Some(turned(img, turn))
}

/// The strokes as a white picture whose alpha is the mask; the window tints it.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn overlay_image(session: &Session, width: u32, height: u32) -> slint::Image {
    if session.strokes().is_empty() || width == 0 || height == 0 {
        return slint::Image::default();
    }
    let long = width.max(height);
    let (width, height) = if long > OVERLAY_SIDE {
        let k = f64::from(OVERLAY_SIDE) / f64::from(long);
        (
            (f64::from(width) * k).round().max(1.0) as u32,
            (f64::from(height) * k).round().max(1.0) as u32,
        )
    } else {
        (width, height)
    };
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
    on!(on_discard, |i| i.retouch_discard());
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
    /// Starts a job that decodes and turns the preview thumbnail.
    fn load_base(&self, path: PathBuf) {
        let Some(e) = self.retouch.as_ref() else {
            return;
        };
        let (tx, turn) = (e.preview_tx.clone(), e.session.turn);
        self.library.scheduler().submit(
            Priority::Interactive,
            "retouch-thumb",
            move |_| -> JobOutcome {
                if let Some(pic) = decode_turned(&path, turn) {
                    let _ = tx.send(Loaded::Base(pic));
                }
                Ok(())
            },
        );
    }

    /// Opens the window for the photo `id` (the picture shown is its current
    /// one: a cleaned photo is cleaned further). When the window is already
    /// open it only comes to the front; the session goes on.
    pub(super) fn open_retouch_for(&mut self, id: MediaId) {
        let Some(w) = self
            .retouch_window
            .as_ref()
            .map(ComponentHandle::clone_strong)
        else {
            return;
        };
        if self.retouch.is_some() {
            self.show_retouch(&w);
            return;
        }
        let Ok(record) = self.library.catalogue().get(id) else {
            return;
        };
        if !can_retouch(&record) || self.retouch_env.is_none() {
            return;
        }
        // A cleaned file that has gone missing falls back to the photo, as
        // the thumbnails do.
        let source = if record.picture_path().is_file() {
            record.picture_path().to_path_buf()
        } else {
            record.path.clone()
        };
        let turn = crate::editor_view::quarter_of(record.extra_rotation());
        let (preview_tx, preview_rx) = unbounded();
        let edit = RetouchEdit {
            id,
            source,
            turn,
            session: Session::new(turn),
            base: None,
            result: None,
            base_image: self.images.get(&id).cloned().unwrap_or_default(),
            model_missing: !model_available(),
            waiting: true,
            run: None,
            save: None,
            pass: 0,
            preview_tx,
            preview_rx,
            preview_image: None,
            keep_pending: None,
            overlay_dirty: false,
            overlay_draws: 0,
        };
        w.set_image(edit.base_image.clone());
        w.set_overlay(slint::Image::default());
        self.retouch = Some(edit);
        // The 1280 px thumbnail is decoded in a job; until then the grid's
        // small picture shows.
        if let Some(p) = self
            .library
            .request_thumb(id, ThumbLevel::Preview, Priority::Interactive)
        {
            self.load_base(p);
        }
        self.sync_retouch();
        self.show_retouch(&w);
    }

    fn show_retouch(&self, w: &RetouchWindow) {
        if let Err(e) = w.show() {
            warn!(error = %e, "cannot show the remove objects window");
            return;
        }
        crate::window_chrome::dark_title_bar(w.window());
        if let Some(main) = self.window.upgrade() {
            crate::window_chrome::keep_above_main(w.window(), main.window());
        }
    }

    /// The preview thumbnail was made while the window waits for it.
    pub(super) fn retouch_preview_ready(&mut self, id: MediaId, path: &Path) {
        if self
            .retouch
            .as_ref()
            .is_some_and(|e| e.id == id && e.waiting && e.session.kept == 0)
        {
            self.load_base(path.to_path_buf());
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
        w.set_waiting_result(e.session.phase == Phase::Preview && e.preview_image.is_none());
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
        e.overlay_draws += 1;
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
            None => e.keep_pending = Some(e.pass),
        }
        e.overlay_dirty = true;
        self.sync_retouch();
    }

    pub(super) fn retouch_try_again(&mut self) {
        let Some(e) = self.retouch.as_mut() else {
            return;
        };
        if e.session.phase != Phase::Preview {
            return;
        }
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

    /// "Close without saving", offered after a failed save: the kept passes
    /// are dropped and the window closes.
    pub(super) fn retouch_discard(&mut self) {
        if self
            .retouch
            .as_ref()
            .is_some_and(|e| e.session.phase == Phase::Failed(FailKind::Save))
        {
            self.retouch_hide();
        }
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
                                        let _ = tx.send(Loaded::Result(pass, small));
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
        let arrived: Vec<Loaded> = e.preview_rx.try_iter().collect();
        let mut changed = false;
        for msg in arrived {
            match msg {
                Loaded::Base(pic) => {
                    e.waiting = false;
                    if e.session.kept == 0 {
                        e.base_image = to_image(&pic);
                        e.overlay_dirty = true;
                        changed = true;
                    }
                }
                Loaded::Result(pass, pic) => {
                    let img = to_image(&pic);
                    if e.keep_pending == Some(pass) {
                        e.keep_pending = None;
                        e.base_image = img;
                        changed = true;
                    } else if pass == e.pass && e.session.phase == Phase::Preview {
                        if let Some(w) = self.retouch_window.as_ref() {
                            w.set_image(img.clone());
                        }
                        e.preview_image = Some(img);
                        changed = true;
                    }
                }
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
                self.images.remove(&id);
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

    /// Context menu and inspector "Remove objects…": the one selected photo.
    pub(super) fn open_retouch_selected(&mut self) {
        let ids = self.selection.ordered(&self.ids);
        let [id] = ids.as_slice() else { return };
        self.open_retouch_for(*id);
    }

    /// Context menu and inspector "Restore original": every selected photo
    /// that has a cleaned copy, in one fix.
    pub(super) fn restore_selected(&mut self) {
        let ids = self.selection.ordered(&self.ids);
        let cleaned: Vec<MediaId> = {
            let cat = self.library.catalogue();
            ids.into_iter()
                .filter(|id| cat.get(*id).is_ok_and(|r| r.organise.cleaned.is_some()))
                .collect()
        };
        if !cleaned.is_empty() {
            self.restore_original(&cleaned);
        }
    }

    /// "Restore original": the cleaned file goes away from these photos.
    pub(super) fn restore_original(&mut self, ids: &[MediaId]) {
        if let Err(e) = self.library.set_cleaned(ids, None) {
            warn!(error = %e, "cannot restore the original photos");
            return;
        }
        for id in ids {
            self.images.remove(id);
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
                self.inner(|i| {
                    i.pump_events();
                    i.pump_retouch();
                });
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
        f.settle();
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
        crate::retouch_run::force_model_missing(true);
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
        f.inner(|i| i.restore_original(&[f.id]));
        assert!(f.stored().is_none());
        assert_eq!(f.fixed.get(), 2);
    }

    /// Puts a 1 x 1 picture into the grid's image cache for the photo.
    fn stale_image(f: &Fixture) {
        let id = f.id;
        f.inner(|i| {
            let px = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::new(1, 1);
            i.images.insert(id, slint::Image::from_rgba8(px));
        });
    }

    fn image_is_stale(f: &Fixture) -> bool {
        let id = f.id;
        let mut stale = false;
        f.inner(|i| {
            stale = i
                .images
                .get(&id)
                .is_some_and(|img| img.size().width == 1 && img.size().height == 1);
        });
        stale
    }

    #[test]
    fn keep_and_close_refresh_the_grid_thumbnail() {
        let f = fixture(true);
        f.open();
        f.brush();
        f.inner(Inner::retouch_remove);
        f.settle();
        stale_image(&f);
        f.inner(Inner::retouch_keep);
        f.inner(Inner::retouch_close);
        f.settle();
        assert!(f.stored().is_some());
        assert!(!image_is_stale(&f));
    }

    #[test]
    fn restore_original_refreshes_the_grid_thumbnail() {
        let f = fixture(true);
        clean(&f, f.id);
        stale_image(&f);
        f.inner(|i| i.restore_original(&[f.id]));
        assert!(!image_is_stale(&f));
    }

    #[test]
    fn an_undo_in_the_editor_refreshes_the_grid_thumbnail() {
        let f = fixture(true);
        clean(&f, f.id);
        stale_image(&f);
        (f.c.fixes_restored_handle())(vec![f.id]);
        f.settle();
        assert!(!image_is_stale(&f));
    }

    fn lib(f: &Fixture) -> crate::ui::LibraryState<'_> {
        f.env.window.global::<crate::ui::LibraryState>()
    }

    fn select(f: &Fixture, ids: &[MediaId]) {
        f.inner(|i| {
            i.selection.ids = ids.iter().copied().collect();
            i.sync_menu_flags();
        });
    }

    fn clean(f: &Fixture, id: MediaId) {
        let p = f.env.dirs.data.join(format!("c{id}.png"));
        std::fs::write(&p, b"x").unwrap();
        f.env.library.set_cleaned(&[id], Some(&p)).unwrap();
    }

    #[test]
    fn menu_flags_follow_the_selection() {
        let f = fixture(true);
        let video = f.env.import(&["video_sdr_h264.mp4"], None)[0];
        f.inner(Inner::refresh);
        select(&f, &[f.id]);
        assert!(lib(&f).get_menu_can_retouch());
        assert!(!lib(&f).get_menu_can_restore());
        select(&f, &[video]);
        assert!(!lib(&f).get_menu_can_retouch());
        select(&f, &[f.id, video]);
        assert!(!lib(&f).get_menu_can_retouch());
        clean(&f, f.id);
        select(&f, &[f.id, video]);
        assert!(lib(&f).get_menu_can_restore(), "any cleaned photo");
        select(&f, &[f.id]);
        assert!(lib(&f).get_menu_can_retouch());
    }

    #[test]
    fn open_retouch_callback_opens_the_selected_photo() {
        let f = fixture(true);
        select(&f, &[f.id]);
        lib(&f).invoke_open_retouch();
        f.settle();
        assert!(f.window().window().is_visible());
    }

    #[test]
    fn restore_callback_clears_all_selected_cleaned_photos_in_one_fix() {
        let f = fixture(true);
        let two = f.env.import(&["photo_portrait.png"], None)[0];
        let video = f.env.import(&["video_sdr_h264.mp4"], None)[0];
        f.inner(Inner::refresh);
        clean(&f, f.id);
        clean(&f, two);
        select(&f, &[f.id, two, video]);
        lib(&f).invoke_restore_original();
        assert!(f.stored().is_none());
        assert!(
            f.env
                .library
                .catalogue()
                .get(two)
                .unwrap()
                .organise
                .cleaned
                .is_none()
        );
        assert_eq!(f.fixed.get(), 1, "one fix for all");
        assert!(!lib(&f).get_menu_can_restore());
    }

    #[test]
    fn inspector_and_cell_show_the_cleaned_state() {
        let f = fixture(true);
        select(&f, &[f.id]);
        f.inner(|i| i.refresh_inspector());
        assert!(!lib(&f).get_inspector().cleaned);
        assert!(lib(&f).get_inspector().can_retouch);
        clean(&f, f.id);
        f.inner(Inner::refresh);
        assert!(lib(&f).get_inspector().cleaned);
        let rec = f.env.library.catalogue().get(f.id).unwrap();
        let mut cell = crate::ui::MediaCell::default();
        crate::library_ui::fill_cell(&mut cell, &rec);
        assert!(cell.cleaned);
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

    struct Failing;
    impl clipforge_retouch::Inpainter for Failing {
        fn size(&self) -> u32 {
            64
        }
        fn inpaint(
            &self,
            _: &Picture,
            _: &clipforge_retouch::Mask,
        ) -> Result<Picture, clipforge_retouch::RetouchError> {
            Err(clipforge_retouch::RetouchError::Model("broken".into()))
        }
    }

    fn keep_one_pass(f: &Fixture) {
        f.brush();
        f.inner(Inner::retouch_remove);
        f.settle();
        f.inner(Inner::retouch_keep);
    }

    #[test]
    fn a_failed_save_can_be_retried_and_then_closes() {
        let f = fixture(true);
        f.open();
        keep_one_pass(&f);
        let cleaned = f.env.dirs.data.join("cleaned");
        std::fs::write(&cleaned, b"x").unwrap();
        f.inner(Inner::retouch_close);
        f.settle();
        assert_eq!(f.phase(), 4);
        std::fs::remove_file(&cleaned).unwrap();
        f.inner(Inner::retouch_close);
        f.settle();
        assert!(!f.window().window().is_visible());
        assert_eq!(f.cleaned_files(), 1);
        assert!(f.stored().is_some());
        assert_eq!(f.fixed.get(), 1);
    }

    #[test]
    fn close_without_saving_after_a_failed_save_drops_the_passes() {
        let f = fixture(true);
        f.open();
        keep_one_pass(&f);
        std::fs::write(f.env.dirs.data.join("cleaned"), b"x").unwrap();
        f.inner(Inner::retouch_close);
        f.settle();
        assert_eq!(f.window().get_fail_kind(), 4);
        f.inner(Inner::retouch_discard);
        assert!(!f.window().window().is_visible());
        assert!(f.stored().is_none());
        assert_eq!(f.fixed.get(), 0);
    }

    #[test]
    fn discard_does_nothing_unless_a_save_failed() {
        let f = fixture(true);
        f.open();
        keep_one_pass(&f);
        f.inner(Inner::retouch_discard);
        assert!(f.window().window().is_visible());
    }

    #[test]
    fn closing_while_running_after_a_kept_pass_saves_the_kept_base() {
        let f = fixture(true);
        f.open();
        keep_one_pass(&f);
        f.brush();
        f.inner(Inner::retouch_remove);
        assert_eq!(f.phase(), 1);
        f.inner(Inner::retouch_close);
        assert_eq!(f.phase(), 3);
        f.settle();
        assert!(!f.window().window().is_visible());
        assert_eq!(f.cleaned_files(), 1);
        assert!(f.stored().is_some());
    }

    #[test]
    fn the_title_bar_close_works_like_done() {
        let f = fixture(true);
        f.open();
        keep_one_pass(&f);
        f.window()
            .window()
            .dispatch_event(slint::platform::WindowEvent::CloseRequested);
        assert_eq!(f.phase(), 3);
        f.settle();
        assert!(!f.window().window().is_visible());
        assert!(f.stored().is_some());
    }

    #[test]
    fn a_model_failure_shows_its_message_and_keeps_the_strokes() {
        let f = fixture(true);
        set_test_model(Arc::new(Failing));
        f.open();
        f.brush();
        f.inner(Inner::retouch_remove);
        f.settle();
        let w = f.window();
        assert_eq!(w.get_phase(), 4);
        assert_eq!(w.get_fail_kind(), 1);
        assert_eq!(
            w.get_fail_text(),
            "Removing failed. Try again or brush a smaller area."
        );
        assert!(w.get_can_remove());
    }

    #[test]
    fn keep_before_the_preview_arrives_adopts_only_that_pass() {
        let f = fixture(true);
        f.open();
        f.settle();
        f.brush();
        f.inner(Inner::retouch_remove);
        assert!(f.env.scheduler.run_one(), "the removal");
        f.inner(Inner::pump_retouch);
        assert_eq!(f.phase(), 2);
        assert!(f.window().get_waiting_result());
        f.inner(Inner::retouch_keep);
        let pass = f.c.inner.borrow().retouch.as_ref().unwrap().pass;
        let send = |p: u64, side: u32| {
            f.inner(|i| {
                let e = i.retouch.as_ref().unwrap();
                let pic = Picture {
                    width: side,
                    height: side,
                    rgba: vec![0; (side * side * 4) as usize],
                };
                e.preview_tx.send(Loaded::Result(p, pic)).unwrap();
                i.pump_retouch();
            });
        };
        // A picture of another pass is not the kept one.
        send(pass + 5, 8);
        f.inner(|i| {
            let e = i.retouch.as_ref().unwrap();
            assert_eq!(e.keep_pending, Some(pass));
            assert!(e.preview_image.is_none());
        });
        send(pass, 4);
        f.inner(|i| {
            let e = i.retouch.as_ref().unwrap();
            assert_eq!(e.keep_pending, None);
            assert_eq!(e.base_image.size().width, 4);
        });
    }

    #[test]
    fn try_again_outside_the_preview_does_nothing() {
        let f = fixture(true);
        f.open();
        f.settle();
        f.brush();
        f.inner(Inner::retouch_remove);
        assert!(f.env.scheduler.run_one());
        f.inner(Inner::pump_retouch);
        f.inner(Inner::retouch_keep);
        let before = f.c.inner.borrow().retouch.as_ref().unwrap().keep_pending;
        assert!(before.is_some());
        f.inner(Inner::retouch_try_again);
        f.inner(|i| {
            let e = i.retouch.as_ref().unwrap();
            assert_eq!(e.keep_pending, before);
            assert_eq!(e.pass, before.unwrap());
        });
    }

    #[test]
    fn an_unchanged_tick_does_not_redraw_the_overlay() {
        let f = fixture(true);
        f.open();
        f.brush();
        f.inner(Inner::pump_retouch);
        let draws = |f: &Fixture| f.c.inner.borrow().retouch.as_ref().unwrap().overlay_draws;
        assert_eq!(draws(&f), 1);
        f.inner(Inner::pump_retouch);
        f.inner(Inner::pump_retouch);
        assert_eq!(draws(&f), 1);
        f.brush();
        f.inner(Inner::pump_retouch);
        assert_eq!(draws(&f), 2);
    }

    #[test]
    fn the_overlay_is_small() {
        let mut s = Session::new(Quarter::None);
        s.begin_stroke(0.5, 0.5);
        let img = overlay_image(&s, 1280, 960);
        assert_eq!(img.size().width, OVERLAY_SIDE);
        assert_eq!(img.size().height, 480);
    }

    #[test]
    fn the_result_preview_is_at_most_1280_and_turned() {
        let p = Picture {
            width: 2000,
            height: 1000,
            rgba: vec![7; 2000 * 1000 * 4],
        };
        let flat = preview_picture(&p, Quarter::None).unwrap();
        assert_eq!((flat.width, flat.height), (1280, 640));
        let turned = preview_picture(&p, Quarter::Cw90).unwrap();
        assert_eq!((turned.width, turned.height), (640, 1280));
        let small = Picture {
            width: 100,
            height: 50,
            rgba: vec![1; 100 * 50 * 4],
        };
        assert_eq!(preview_picture(&small, Quarter::None).unwrap().width, 100);
    }

    #[test]
    fn a_cleaned_photo_opens_on_its_cleaned_file() {
        let f = fixture(true);
        f.open();
        keep_one_pass(&f);
        f.inner(Inner::retouch_close);
        f.settle();
        let stored = f.stored().unwrap();
        f.open();
        f.inner(|i| assert_eq!(i.retouch.as_ref().unwrap().source, stored));
    }

    #[test]
    fn a_missing_cleaned_file_falls_back_to_the_photo() {
        let f = fixture(true);
        let rec = f.env.library.catalogue().get(f.id).unwrap();
        f.env
            .library
            .set_cleaned(&[f.id], Some(Path::new("/nonexistent/cleaned.png")))
            .unwrap();
        f.open();
        f.inner(|i| assert_eq!(i.retouch.as_ref().unwrap().source, rec.path));
        f.brush();
        f.inner(Inner::retouch_remove);
        f.settle();
        assert_eq!(f.phase(), 2, "the removal reads the photo");
    }

    #[test]
    fn opening_again_keeps_the_session() {
        let f = fixture(true);
        f.open();
        f.brush();
        f.open();
        assert!(f.window().get_has_strokes());
        assert!(f.window().window().is_visible());
    }
}
