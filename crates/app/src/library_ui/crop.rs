//! The crop area window (#32, ADR-0022) and the menu flags for it and
//! "Add as collage". Part of `library_ui`; works on the same `Inner`.

use std::cell::RefCell;
use std::rc::Rc;

use clipforge_core::Aspect;
use clipforge_core::project::Quarter;
use clipforge_library::{ProbeState, ThumbLevel};
use clipforge_media::MediaKind;
use slint::{ComponentHandle, SharedString};
use tracing::warn;

use super::Inner;
use crate::crop_view::{CropEdit, Drag, Grip, HANDLES, Modifiers, Shape, shown_rect};
use crate::reentry::run_or_defer;
use crate::ui::{CropAreaWindow, LibraryState};

/// Hit tolerance of the handles, a share of the photo's shorter side
/// (about 10 px on the largest canvas).
const TOLERANCE: f64 = 0.025;

/// The photo being edited in the crop area window.
#[derive(Clone, Debug)]
pub(super) struct CropWindowEdit {
    id: clipforge_core::MediaId,
    /// The library's rotation fix: the window shows the photo turned.
    turn: Quarter,
    /// The rectangle and its shape.
    edit: CropEdit,
    /// The pointer gesture in progress.
    drag: Option<Drag>,
    /// Waiting for the 1280 px preview (a smaller picture shows until then).
    waiting: bool,
}

/// The number the window's cursor logic uses for a grip.
fn grip_index(g: Grip) -> i32 {
    match g {
        Grip::Body => 0,
        Grip::Outside => 9,
        h => HANDLES
            .iter()
            .position(|x| *x == h)
            .map_or(9, |i| i as i32 + 1),
    }
}

/// The crop area window, created hidden at start; its callbacks reach
/// the library controller.
pub(super) fn create_window(inner: &Rc<RefCell<Inner>>) -> Option<CropAreaWindow> {
    let fw = CropAreaWindow::new()
        .inspect_err(|e| warn!(error = %e, "cannot create the crop area window"))
        .ok()?;
    fw.global::<crate::ui::Shell>()
        .set_macos(cfg!(target_os = "macos"));
    let t = Rc::clone(inner);
    fw.on_crop_pointer(move |kind, x, y, shift, alt| {
        run_or_defer(&t, move |i| i.crop_pointer(kind, x, y, shift, alt));
    });
    let t = Rc::clone(inner);
    fw.on_crop_nudge(move |dx, dy, shift| run_or_defer(&t, move |i| i.crop_nudge(dx, dy, shift)));
    let t = Rc::clone(inner);
    fw.on_shape_chosen(move |frame| run_or_defer(&t, move |i| i.crop_shape(frame)));
    let t = Rc::clone(inner);
    fw.on_whole_photo(move || run_or_defer(&t, |i| i.crop_whole_photo()));
    let t = Rc::clone(inner);
    fw.on_save(move || run_or_defer(&t, |i| i.crop_close(true, false)));
    let t = Rc::clone(inner);
    fw.on_cancel(move || run_or_defer(&t, |i| i.crop_close(false, false)));
    let t = Rc::clone(inner);
    fw.on_remove(move || run_or_defer(&t, |i| i.crop_close(false, true)));
    let t = Rc::clone(inner);
    fw.window().on_close_requested(move || {
        // The title bar's close button works like Cancel.
        run_or_defer(&t, |i| i.crop_close(false, false));
        slint::CloseRequestResponse::HideWindow
    });
    Some(fw)
}

/// A picture file as a Slint image turned by `turn`, with its shown size.
pub(super) fn load_turned(
    path: &std::path::Path,
    turn: Quarter,
) -> Option<(slint::Image, u32, u32)> {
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

/// A crop area can be set on photos whose probe finished.
pub(super) fn can_set_crop(r: &clipforge_library::MediaRecord) -> bool {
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
        // The collage and crop commands take at most six items: no record
        // reads for a large selection (Ctrl+A on thousands).
        if self.selection.ids.len() > clipforge_core::collage::MAX_SLOTS {
            let s = w.global::<LibraryState>();
            s.set_menu_can_crop(false);
            s.set_menu_can_retouch(false);
            s.set_menu_can_restore(false);
            s.set_menu_can_collage(false);
            return;
        }
        let ids = self.selection.ordered(&self.ids);
        let cat = self.library.catalogue();
        let records: Vec<_> = ids.iter().filter_map(|id| cat.get(*id).ok()).collect();
        drop(cat);
        let s = w.global::<LibraryState>();
        s.set_menu_can_crop(records.len() == 1 && records.iter().all(can_set_crop));
        s.set_menu_can_retouch(
            records.len() == 1 && records.iter().all(super::LibraryController::can_retouch),
        );
        s.set_menu_can_restore(records.iter().any(|r| r.organise.cleaned.is_some()));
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

    /// Opens the crop area window for the one selected photo, above the
    /// main window.
    pub(super) fn open_crop(&mut self) {
        let ids = self.selection.ordered(&self.ids);
        let [id] = ids.as_slice() else { return };
        self.open_crop_for(*id);
    }

    /// The project's frame shape (16:9 with no project open).
    fn frame_aspect(&self) -> Aspect {
        self.frame_aspect
            .as_ref()
            .map_or(Aspect::Landscape16x9, |f| f())
    }

    /// Opens the crop area window for the photo `id`.
    pub(super) fn open_crop_for(&mut self, id: clipforge_core::MediaId) {
        let id = &id;
        let Ok(record) = self.library.catalogue().get(*id) else {
            return;
        };
        if record.kind != MediaKind::Photo {
            return;
        }
        let Some(fw) = self.crop_window.as_ref().map(ComponentHandle::clone_strong) else {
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
        let frame = self.frame_aspect();
        let picture_aspect = f64::from(sw.max(1)) / f64::from(sh.max(1));
        let mut edit = CropWindowEdit {
            id: *id,
            turn,
            edit: CropEdit::open(
                record.organise.crop.map(|a| shown_rect(a, turn)),
                picture_aspect,
                frame.ratio(),
            ),
            drag: None,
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
        fw.set_had(record.organise.crop.is_some());
        fw.set_frame_label(SharedString::from(crate::crop_view::frame_label(frame)));
        fw.set_cursor_grip(9);
        #[allow(clippy::cast_possible_truncation)]
        fw.set_aspect(picture_aspect as f32);
        self.crop_edit = Some(edit);
        self.sync_crop();
        if let Err(e) = fw.show() {
            warn!(error = %e, "cannot show the crop area window");
            return;
        }
        crate::window_chrome::dark_title_bar(fw.window());
        if let Some(main) = self.window.upgrade() {
            crate::window_chrome::keep_above_main(fw.window(), main.window());
        }
    }

    /// The preview thumbnail arrived while the window waits for it.
    pub(super) fn crop_preview_ready(
        &mut self,
        id: clipforge_core::MediaId,
        path: &std::path::Path,
    ) {
        let Some(edit) = self.crop_edit.as_mut().filter(|e| e.id == id && e.waiting) else {
            return;
        };
        edit.waiting = false;
        let turn = edit.turn;
        if let (Some((img, ..)), Some(fw)) = (load_turned(path, turn), self.crop_window.as_ref()) {
            fw.set_image(img);
            fw.set_has_image(true);
        }
    }

    /// Pushes the rectangle and the shape to the window.
    fn sync_crop(&self) {
        let (Some(edit), Some(fw)) = (self.crop_edit.as_ref(), self.crop_window.as_ref()) else {
            return;
        };
        let r = edit.edit.rect;
        #[allow(clippy::cast_possible_truncation)]
        {
            fw.set_crop_x(r.x as f32);
            fw.set_crop_y(r.y as f32);
            fw.set_crop_w(r.w as f32);
            fw.set_crop_h(r.h as f32);
        }
        fw.set_frame_locked(edit.edit.shape == Shape::Frame);
    }

    /// Pointer in the crop canvas: kind 0 down, 1 move, 2 up, 3 hover;
    /// positions are fractions of the shown photo.
    pub(super) fn crop_pointer(&mut self, kind: i32, x: f32, y: f32, shift: bool, alt: bool) {
        let (x, y) = (f64::from(x), f64::from(y));
        let Some(edit) = self.crop_edit.as_mut() else {
            return;
        };
        match kind {
            0 => edit.drag = Some(edit.edit.press(x, y, TOLERANCE)),
            1 => {
                if let Some(d) = edit.drag {
                    edit.edit.drag(&d, x, y, Modifiers { shift, alt });
                }
            }
            2 => {
                if let Some(d) = edit.drag.take() {
                    edit.edit.drag(&d, x, y, Modifiers { shift, alt });
                }
            }
            _ => {}
        }
        // The cursor follows the grip under the pointer, but stays on the
        // grip being dragged.
        if edit.drag.is_none() {
            let grip = grip_index(edit.edit.hit(x, y, TOLERANCE));
            if let Some(fw) = self.crop_window.as_ref() {
                fw.set_cursor_grip(grip);
            }
        }
        self.sync_crop();
    }

    pub(super) fn crop_nudge(&mut self, dx: i32, dy: i32, shift: bool) {
        if let Some(edit) = self.crop_edit.as_mut() {
            edit.edit.nudge(dx, dy, shift);
        }
        self.sync_crop();
    }

    /// The segmented control: `true` locks the frame shape.
    pub(super) fn crop_shape(&mut self, frame: bool) {
        if let Some(edit) = self.crop_edit.as_mut() {
            edit.edit
                .set_shape(if frame { Shape::Frame } else { Shape::Free });
        }
        self.sync_crop();
    }

    pub(super) fn crop_whole_photo(&mut self) {
        if let Some(edit) = self.crop_edit.as_mut() {
            edit.edit.whole_photo();
        }
        self.sync_crop();
    }

    /// Save (or with `remove` take the crop area away), close the window,
    /// and let the open project follow. Cancel writes nothing.
    pub(super) fn crop_close(&mut self, save: bool, remove: bool) {
        let edit = self.crop_edit.take();
        if let Some(fw) = self.crop_window.as_ref().map(ComponentHandle::clone_strong) {
            if let Some(main) = self.window.upgrade() {
                crate::window_chrome::release_from_main(fw.window(), main.window());
            }
            let _ = fw.hide();
            fw.set_image(slint::Image::default());
        }
        let Some(edit) = edit.filter(|_| save || remove) else {
            return;
        };
        let area = (!remove).then(|| edit.edit.to_area(edit.turn));
        if let Err(e) = self.library.catalogue().set_crop(&[edit.id], area) {
            warn!(error = %e, "cannot save the crop area");
            return;
        }
        self.fixed(&[edit.id]);
        self.refresh();
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use clipforge_core::CropArea;

    use super::*;
    use crate::test_support::{TestEnv, env};

    struct Fixture {
        env: TestEnv,
        id: clipforge_core::MediaId,
        c: crate::library_ui::LibraryController,
        fixed: Rc<Cell<u32>>,
    }

    fn fixture() -> Fixture {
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
            self.c.inner.borrow_mut().open_crop_for(self.id);
        }

        fn window(&self) -> CropAreaWindow {
            self.c
                .inner
                .borrow()
                .crop_window
                .as_ref()
                .unwrap()
                .clone_strong()
        }

        fn stored(&self) -> Option<CropArea> {
            self.env
                .library
                .catalogue()
                .get(self.id)
                .unwrap()
                .organise
                .crop
        }

        fn rect(&self) -> (f32, f32, f32, f32) {
            let w = self.window();
            (
                w.get_crop_x(),
                w.get_crop_y(),
                w.get_crop_w(),
                w.get_crop_h(),
            )
        }
    }

    #[test]
    fn opening_without_an_area_shows_the_frame_shaped_whole_photo() {
        let f = fixture();
        f.open();
        let w = f.window();
        assert!(w.window().is_visible());
        assert!(w.get_frame_locked());
        assert!(!w.get_had());
        assert_eq!(w.get_frame_label(), "16:9");
        let (_, _, rw, rh) = f.rect();
        let photo = w.get_aspect();
        assert!(
            (rw * photo / rh - 16.0 / 9.0).abs() < 0.02,
            "{rw} {rh} {photo}"
        );
        assert!(rw >= 0.99 || rh >= 0.99, "the largest frame-shaped rect");
    }

    #[test]
    fn opening_with_a_free_area_shows_it_and_the_free_shape() {
        let f = fixture();
        let area = CropArea {
            x: 1_000,
            y: 2_000,
            width: 3_000,
            height: 6_000,
        };
        f.env
            .library
            .catalogue()
            .set_crop(&[f.id], Some(area))
            .unwrap();
        f.open();
        let w = f.window();
        assert!(w.get_had());
        assert!(!w.get_frame_locked());
        let (x, y, rw, rh) = f.rect();
        assert!((x - 0.1).abs() < 1e-4 && (y - 0.2).abs() < 1e-4);
        assert!((rw - 0.3).abs() < 1e-4 && (rh - 0.6).abs() < 1e-4);
    }

    #[test]
    fn dragging_the_body_moves_the_rectangle_and_save_writes_it_once() {
        let f = fixture();
        f.env
            .library
            .catalogue()
            .set_crop(
                &[f.id],
                Some(CropArea {
                    x: 1_000,
                    y: 1_000,
                    width: 4_000,
                    height: 4_000,
                }),
            )
            .unwrap();
        f.open();
        let (x0, y0, ..) = f.rect();
        {
            let mut i = f.c.inner.borrow_mut();
            i.crop_pointer(0, 0.3, 0.3, false, false);
            i.crop_pointer(1, 0.4, 0.35, false, false);
            i.crop_pointer(2, 0.4, 0.35, false, false);
        }
        let (x, y, ..) = f.rect();
        assert!((x - x0 - 0.1).abs() < 1e-4 && (y - y0 - 0.05).abs() < 1e-4);
        assert_eq!(f.fixed.get(), 0);
        f.c.inner.borrow_mut().crop_close(true, false);
        let saved = f.stored().expect("saved");
        assert_eq!((saved.x, saved.y), (2_000, 1_500));
        assert_eq!(f.fixed.get(), 1, "one write-back, one undo step");
        assert!(!f.window().window().is_visible());
    }

    #[test]
    fn remove_clears_the_area_and_cancel_writes_nothing() {
        let f = fixture();
        let area = CropArea {
            x: 500,
            y: 500,
            width: 5_000,
            height: 5_000,
        };
        f.env
            .library
            .catalogue()
            .set_crop(&[f.id], Some(area))
            .unwrap();
        f.open();
        f.c.inner.borrow_mut().crop_nudge(1, 0, false);
        f.window().invoke_cancel();
        f.c.inner.borrow_mut().crop_close(false, false);
        assert_eq!(f.stored(), Some(area));
        assert_eq!(f.fixed.get(), 0);
        f.open();
        f.c.inner.borrow_mut().crop_close(false, true);
        assert_eq!(f.stored(), None, "None, never Some(WHOLE)");
        assert_eq!(f.fixed.get(), 1);
    }

    #[test]
    fn the_shape_buttons_and_whole_photo_only_change_the_window() {
        let f = fixture();
        f.open();
        f.c.inner.borrow_mut().crop_shape(false);
        assert!(!f.window().get_frame_locked());
        f.c.inner.borrow_mut().crop_whole_photo();
        assert_eq!(f.rect(), (0.0, 0.0, 1.0, 1.0));
        f.c.inner.borrow_mut().crop_shape(true);
        assert!(f.window().get_frame_locked());
        assert_eq!(f.stored(), None, "nothing is written before Save");
    }

    #[test]
    fn hovering_reports_the_grip_for_the_cursor() {
        let f = fixture();
        f.open();
        f.c.inner.borrow_mut().crop_shape(false);
        f.c.inner.borrow_mut().crop_whole_photo();
        f.c.inner
            .borrow_mut()
            .crop_pointer(3, 0.5, 0.5, false, false);
        assert_eq!(f.window().get_cursor_grip(), 0, "body");
        f.c.inner
            .borrow_mut()
            .crop_pointer(3, 1.0, 0.5, false, false);
        assert_eq!(f.window().get_cursor_grip(), 3, "east handle");
    }

    #[test]
    fn undoing_a_save_restores_the_old_area_in_the_library() {
        let f = fixture();
        let old = CropArea {
            x: 1_000,
            y: 1_000,
            width: 4_000,
            height: 4_000,
        };
        f.env
            .library
            .catalogue()
            .set_crop(&[f.id], Some(old))
            .unwrap();
        let editor = f.env.editor();
        f.c.connect_media_fixed(editor.media_fixed_handle());
        editor.add_media_handle()(vec![f.id]);
        f.env.run_jobs();
        f.open();
        f.c.inner.borrow_mut().crop_nudge(1, 1, false);
        f.c.inner.borrow_mut().crop_close(true, false);
        let saved = f.stored().expect("saved");
        assert_ne!(saved, old);
        f.env
            .window
            .global::<crate::ui::EditorState>()
            .invoke_undo();
        assert_eq!(f.stored(), Some(old), "the library follows the undo");
    }
}
