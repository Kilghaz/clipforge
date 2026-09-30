//! The focus point dialog and "Add as collage" (docs/ux/decisions/
//! collage-focus.md). Part of `library_ui`; works on the same `Inner`.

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
use crate::ui::LibraryState;

/// The photo being edited in the focus point dialog.
#[derive(Clone, Debug)]
pub(super) struct FocusEdit {
    id: clipforge_core::MediaId,
    /// The library's rotation fix: the dialog shows the photo turned.
    turn: Quarter,
    /// Width / height as shown.
    aspect: f64,
    /// The focus on the shown photo.
    focus: Focus,
    /// Waiting for the 1280 px preview (a smaller picture shows until then).
    waiting: bool,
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

impl Inner {
    /// What the item context menu offers for the selection.
    pub(super) fn sync_menu_flags(&self) {
        let Some(w) = self.window.upgrade() else {
            return;
        };
        let ids = self.selection.ordered(&self.ids);
        let cat = self.library.catalogue();
        let records: Vec<_> = ids.iter().filter_map(|id| cat.get(*id).ok()).collect();
        drop(cat);
        let photo = |r: &clipforge_library::MediaRecord| {
            r.kind == MediaKind::Photo && r.probe == ProbeState::Done
        };
        let s = w.global::<LibraryState>();
        s.set_menu_can_focus(records.len() == 1 && records.iter().all(photo));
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

    /// Opens the dialog for the one selected photo.
    pub(super) fn open_focus(&mut self) {
        let ids = self.selection.ordered(&self.ids);
        let [id] = ids.as_slice() else { return };
        let Ok(record) = self.library.catalogue().get(*id) else {
            return;
        };
        if record.kind != MediaKind::Photo {
            return;
        }
        let turn = crate::editor_view::quarter_of(record.extra_rotation());
        let (fw, fh) = record
            .info
            .as_ref()
            .and_then(clipforge_media::MediaInfo::display_size)
            .unwrap_or((3, 2));
        let (sw, sh) = if turn.swaps_dimensions() {
            (fh, fw)
        } else {
            (fw, fh)
        };
        let mut edit = FocusEdit {
            id: *id,
            turn,
            aspect: f64::from(sw.max(1)) / f64::from(sh.max(1)),
            focus: focus_shown(record.organise.focus, turn),
            waiting: false,
        };
        let Some(w) = self.window.upgrade() else {
            return;
        };
        let s = w.global::<LibraryState>();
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
                s.set_focus_image(img);
                s.set_focus_has_image(true);
            }
            None => {
                edit.waiting = true;
                let small = self.images.get(id).cloned();
                s.set_focus_has_image(small.is_some());
                s.set_focus_image(small.unwrap_or_default());
            }
        }
        s.set_focus_name(SharedString::from(record.file_name()));
        s.set_focus_had(record.organise.focus.is_some());
        #[allow(clippy::cast_possible_truncation)]
        s.set_focus_aspect(edit.aspect as f32);
        self.focus_edit = Some(edit);
        self.sync_focus_point();
        s.set_focus_open(true);
    }

    /// The preview thumbnail arrived while the dialog waits for it.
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
        if let (Some((img, ..)), Some(w)) = (load_turned(path, turn), self.window.upgrade()) {
            let s = w.global::<LibraryState>();
            s.set_focus_image(img);
            s.set_focus_has_image(true);
        }
    }

    fn sync_focus_point(&self) {
        let (Some(edit), Some(w)) = (self.focus_edit.as_ref(), self.window.upgrade()) else {
            return;
        };
        let s = w.global::<LibraryState>();
        let (x, y, fw, fh) = focus_view(edit.focus, edit.aspect);
        #[allow(clippy::cast_possible_truncation)]
        {
            s.set_focus_x(x as f32);
            s.set_focus_y(y as f32);
            s.set_focus_w(fw as f32);
            s.set_focus_h(fh as f32);
            s.set_focus_rx_percent(f32::from(edit.focus.rx) / 100.0);
            s.set_focus_ry_percent(f32::from(edit.focus.ry) / 100.0);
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

    /// Save (or with `remove` take the focus away), close, and let the open
    /// project follow.
    pub(super) fn focus_close(&mut self, save: bool, remove: bool) {
        let edit = self.focus_edit.take();
        if let Some(w) = self.window.upgrade() {
            let s = w.global::<LibraryState>();
            s.set_focus_open(false);
            s.set_focus_image(slint::Image::default());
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
