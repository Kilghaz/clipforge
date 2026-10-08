//! The focus point window and "Add as collage" (docs/ux/decisions/
//! collage-focus.md). Part of `library_ui`; works on the same `Inner`.

use std::cell::RefCell;
use std::rc::Rc;

use clipforge_core::Focus;
use clipforge_core::project::Quarter;
use clipforge_library::{ProbeState, ThumbLevel};
use clipforge_media::MediaKind;
use slint::{ComponentHandle, SharedString};
use tracing::warn;

use super::Inner;
use crate::library_view::{
    focus_nudge, focus_pointer, focus_shown, focus_sizes, focus_stored, focus_view,
};
use crate::reentry::run_or_defer;
use crate::ui::{FocusWindow, LibraryState};

/// The photo being edited in the focus point window.
#[derive(Clone, Debug)]
pub(super) struct FocusEdit {
    id: clipforge_core::MediaId,
    /// The library's rotation fix: the window shows the photo turned.
    turn: Quarter,
    /// Width / height as shown.
    aspect: f64,
    /// The focus on the shown photo.
    focus: Focus,
    /// Waiting for the 1280 px preview (a smaller picture shows until then).
    waiting: bool,
}

/// The focus point window, created hidden at start; its callbacks reach
/// the library controller.
pub(super) fn create_window(inner: &Rc<RefCell<Inner>>) -> Option<FocusWindow> {
    let fw = FocusWindow::new()
        .inspect_err(|e| warn!(error = %e, "cannot create the focus point window"))
        .ok()?;
    fw.global::<crate::ui::Shell>()
        .set_macos(cfg!(target_os = "macos"));
    let t = Rc::clone(inner);
    fw.on_pointer(move |kind, x, y| run_or_defer(&t, move |i| i.focus_pointer(kind, x, y)));
    let t = Rc::clone(inner);
    fw.on_nudge(move |dx, dy| run_or_defer(&t, move |i| i.focus_nudge(dx, dy)));
    let t = Rc::clone(inner);
    fw.on_size(move |rx, ry| run_or_defer(&t, move |i| i.focus_size(rx, ry)));
    let t = Rc::clone(inner);
    fw.on_save(move || run_or_defer(&t, |i| i.focus_close(true, false)));
    let t = Rc::clone(inner);
    fw.on_cancel(move || run_or_defer(&t, |i| i.focus_close(false, false)));
    let t = Rc::clone(inner);
    fw.on_remove(move || run_or_defer(&t, |i| i.focus_close(false, true)));
    let t = Rc::clone(inner);
    fw.window().on_close_requested(move || {
        // The title bar's close button works like Cancel.
        run_or_defer(&t, |i| i.focus_close(false, false));
        slint::CloseRequestResponse::HideWindow
    });
    Some(fw)
}

/// A picture file as a Slint image turned by `turn`, with its shown size.
fn load_turned(path: &std::path::Path, turn: Quarter) -> Option<(slint::Image, u32, u32)> {
    let img = image::open(path).ok()?;
    let img = match turn {
        Quarter::None => img,
        Quarter::Cw90 => img.rotate90(),
        Quarter::Cw180 => img.rotate180(),
        Quarter::Cw270 => img.rotate270(),
    };
    let rgba = img.into_rgba8();
    let (w, h) = rgba.dimensions();
    let buffer =
        slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(rgba.as_raw(), w, h);
    Some((slint::Image::from_rgba8(buffer), w, h))
}

/// A focus point can be set on photos whose probe finished.
pub(super) fn can_set_focus(r: &clipforge_library::MediaRecord) -> bool {
    r.kind == MediaKind::Photo && r.probe == ProbeState::Done
}

impl Inner {
    /// What the item context menu offers for the selection.
    pub(super) fn sync_menu_flags(&self) {
        let Some(w) = self.window.upgrade() else {
            return;
        };
        let used = self.selection.ids.iter().any(|id| self.used.contains(id));
        w.global::<LibraryState>()
            .set_menu_can_show_in_timeline(used);
        // The collage and focus commands take at most six items: no record
        // reads for a large selection (Ctrl+A on thousands).
        if self.selection.ids.len() > clipforge_core::collage::MAX_SLOTS {
            let s = w.global::<LibraryState>();
            s.set_menu_can_focus(false);
            s.set_menu_can_collage(false);
            return;
        }
        let ids = self.selection.ordered(&self.ids);
        let cat = self.library.catalogue();
        let records: Vec<_> = ids.iter().filter_map(|id| cat.get(*id).ok()).collect();
        drop(cat);
        let s = w.global::<LibraryState>();
        s.set_menu_can_focus(records.len() == 1 && records.iter().all(can_set_focus));
        s.set_menu_can_collage(
            (clipforge_core::collage::MIN_SLOTS..=clipforge_core::collage::MAX_SLOTS)
                .contains(&records.len())
                && records
                    .iter()
                    .all(|r| matches!(r.kind, MediaKind::Photo | MediaKind::Video)),
        );
    }

    /// Context menu "Add as collage".
    pub(super) fn add_selection_as_collage(&self) {
        let ids = self.selection.ordered(&self.ids);
        if let (false, Some(hook)) = (ids.is_empty(), self.add_collage.clone()) {
            hook(ids);
        }
    }

    /// Opens the focus point window for the one selected photo, above the
    /// main window.
    pub(super) fn open_focus(&mut self) {
        let ids = self.selection.ordered(&self.ids);
        let [id] = ids.as_slice() else { return };
        self.open_focus_for(*id);
    }

    /// Opens the focus point window for the photo `id`.
    pub(super) fn open_focus_for(&mut self, id: clipforge_core::MediaId) {
        let id = &id;
        let Ok(record) = self.library.catalogue().get(*id) else {
            return;
        };
        if record.kind != MediaKind::Photo {
            return;
        }
        let Some(fw) = self
            .focus_window
            .as_ref()
            .map(ComponentHandle::clone_strong)
        else {
            return;
        };
        let turn = crate::editor_view::quarter_of(record.extra_rotation());
        let (w, h) = record
            .info
            .as_ref()
            .and_then(clipforge_media::MediaInfo::display_size)
            .unwrap_or((3, 2));
        let (sw, sh) = if turn.swaps_dimensions() {
            (h, w)
        } else {
            (w, h)
        };
        let mut edit = FocusEdit {
            id: *id,
            turn,
            aspect: f64::from(sw.max(1)) / f64::from(sh.max(1)),
            focus: focus_shown(record.organise.focus, turn),
            waiting: false,
        };
        // The 1280 px preview (in the file's orientation); until it is
        // made, the grid's small picture (already turned).
        match self
            .library
            .request_thumb(
                *id,
                ThumbLevel::Preview,
                clipforge_jobs::Priority::Interactive,
            )
            .and_then(|p| load_turned(&p, turn))
        {
            Some((img, ..)) => {
                fw.set_image(img);
                fw.set_has_image(true);
            }
            None => {
                edit.waiting = true;
                let small = self.images.get(id).cloned();
                fw.set_has_image(small.is_some());
                fw.set_image(small.unwrap_or_default());
            }
        }
        fw.set_photo_name(SharedString::from(record.file_name()));
        fw.set_had(record.organise.focus.is_some());
        #[allow(clippy::cast_possible_truncation)]
        fw.set_aspect(edit.aspect as f32);
        self.focus_edit = Some(edit);
        self.sync_focus_point();
        if let Err(e) = fw.show() {
            warn!(error = %e, "cannot show the focus point window");
            return;
        }
        crate::window_chrome::dark_title_bar(fw.window());
        if let Some(main) = self.window.upgrade() {
            crate::window_chrome::keep_above_main(fw.window(), main.window());
        }
    }

    /// The preview thumbnail arrived while the window waits for it.
    pub(super) fn focus_preview_ready(
        &mut self,
        id: clipforge_core::MediaId,
        path: &std::path::Path,
    ) {
        let Some(edit) = self.focus_edit.as_mut().filter(|e| e.id == id && e.waiting) else {
            return;
        };
        edit.waiting = false;
        let turn = edit.turn;
        if let (Some((img, ..)), Some(fw)) = (load_turned(path, turn), self.focus_window.as_ref()) {
            fw.set_image(img);
            fw.set_has_image(true);
        }
    }

    fn sync_focus_point(&self) {
        let (Some(edit), Some(fw)) = (self.focus_edit.as_ref(), self.focus_window.as_ref()) else {
            return;
        };
        let (x, y, w, h) = focus_view(edit.focus, edit.aspect);
        #[allow(clippy::cast_possible_truncation)]
        {
            fw.set_focus_x(x as f32);
            fw.set_focus_y(y as f32);
            fw.set_focus_w(w as f32);
            fw.set_focus_h(h as f32);
            fw.set_rx_percent(f32::from(edit.focus.rx) / 100.0);
            fw.set_ry_percent(f32::from(edit.focus.ry) / 100.0);
        }
    }

    fn edit_focus(&mut self, change: impl FnOnce(Focus, f64) -> Focus) {
        if let Some(edit) = self.focus_edit.as_mut() {
            edit.focus = change(edit.focus, edit.aspect);
        }
        self.sync_focus_point();
    }

    pub(super) fn focus_pointer(&mut self, kind: i32, fx: f32, fy: f32) {
        self.edit_focus(|f, aspect| focus_pointer(f, kind, f64::from(fx), f64::from(fy), aspect));
    }

    pub(super) fn focus_nudge(&mut self, dx: f32, dy: f32) {
        self.edit_focus(|f, _| focus_nudge(f, f64::from(dx), f64::from(dy)));
    }

    pub(super) fn focus_size(&mut self, rx: f32, ry: f32) {
        self.edit_focus(|f, _| focus_sizes(f, f64::from(rx), f64::from(ry)));
    }

    /// Save (or with `remove` take the focus away), close the window, and
    /// let the open project follow.
    pub(super) fn focus_close(&mut self, save: bool, remove: bool) {
        let edit = self.focus_edit.take();
        if let Some(fw) = self
            .focus_window
            .as_ref()
            .map(ComponentHandle::clone_strong)
        {
            if let Some(main) = self.window.upgrade() {
                crate::window_chrome::release_from_main(fw.window(), main.window());
            }
            let _ = fw.hide();
            fw.set_image(slint::Image::default());
        }
        let Some(edit) = edit.filter(|_| save || remove) else {
            return;
        };
        let focus = (!remove).then(|| focus_stored(edit.focus, edit.turn));
        if let Err(e) = self.library.catalogue().set_focus(&[edit.id], focus) {
            warn!(error = %e, "cannot save the focus point");
            return;
        }
        self.fixed(&[edit.id]);
        self.refresh();
    }
}
