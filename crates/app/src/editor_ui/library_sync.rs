//! Crop area write-back to the library on undo and redo, #26. Part of
//! `editor_ui`; works on the same `Inner` state.

use std::collections::BTreeMap;

use clipforge_core::{MediaId, MediaRef};
use tracing::warn;

use super::Inner;
use crate::editor_view;

impl Inner {
    /// After an undo or redo: the crop areas that differ from `before`
    /// go to the library too, so they stay after the project is closed and
    /// reopened (and show in the library). Crop areas only (the cleaned copy is ST-28's): rotation and date
    /// fixes are not written back. The catalogue is written directly, so
    /// the library's "fixed" hook does not fire and no new edit appears.
    pub(super) fn write_fixes_back(&self, before: &BTreeMap<MediaId, MediaRef>) {
        let changes = editor_view::fix_changes(before, &self.project.media);
        if changes.is_empty() {
            return;
        }
        {
            let mut cat = self.library.catalogue();
            for (id, crop) in &changes {
                if let Err(e) = cat.set_crop(&[*id], *crop) {
                    warn!(%id, error = %e, "could not write the restored crop area to the library");
                }
            }
        }
        if let Some(hook) = &self.focus_restored {
            hook(changes.into_iter().map(|(id, _)| id).collect());
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use clipforge_core::project::Quarter;
    use clipforge_core::{Command, CropArea};

    use super::*;
    use crate::editor_ui::EditorController;
    use crate::test_support::{TestEnv, env};

    fn area(x: u16, y: u16) -> CropArea {
        CropArea {
            x,
            y,
            width: 5_000,
            height: 4_000,
        }
    }

    fn setup(env: &TestEnv) -> (EditorController, MediaId, Rc<RefCell<Vec<Vec<MediaId>>>>) {
        let ids = env.import(&["photo_landscape.jpg"], None);
        let c = env.editor();
        let told = Rc::new(RefCell::new(Vec::new()));
        let t = Rc::clone(&told);
        c.connect_focus_restored(Rc::new(move |ids| t.borrow_mut().push(ids)));
        c.add_media_handle()(ids.clone());
        env.run_jobs();
        (c, ids[0], told)
    }

    /// What saving the crop window does: the library stores the
    /// crop area, then tells the editor with the record's reference.
    fn set_crop(env: &TestEnv, c: &EditorController, id: MediaId, crop: Option<CropArea>) {
        let r = {
            let mut cat = env.library.catalogue();
            cat.set_crop(&[id], crop).unwrap();
            editor_view::media_ref_for(&cat.get(id).unwrap()).unwrap()
        };
        c.media_fixed_handle()(vec![r]);
    }

    fn library_crop(env: &TestEnv, id: MediaId) -> Option<CropArea> {
        env.library.catalogue().get(id).unwrap().organise.crop
    }

    #[test]
    fn undo_restores_the_library_crop() {
        let e = env();
        let (c, id, _) = setup(&e);
        let (a, b) = (area(2_000, 3_000), area(1_000, 1_000));
        set_crop(&e, &c, id, Some(a));
        set_crop(&e, &c, id, Some(b));
        assert_eq!(library_crop(&e, id), Some(b));
        c.inner.borrow_mut().undo();
        assert_eq!(library_crop(&e, id), Some(a));
        assert_eq!(c.inner.borrow().project.media[&id].crop, Some(a));
        c.inner.borrow_mut().redo();
        assert_eq!(library_crop(&e, id), Some(b));
    }

    #[test]
    fn undo_of_a_first_crop_removes_it_from_the_library() {
        let e = env();
        let (c, id, _) = setup(&e);
        set_crop(&e, &c, id, Some(area(1_000, 1_000)));
        c.inner.borrow_mut().undo();
        assert_eq!(library_crop(&e, id), None);
    }

    #[test]
    fn stored_crop_uses_the_orientation_of_the_library() {
        let e = env();
        let (c, id, _) = setup(&e);
        let f = area(2_000, 3_000);
        set_crop(&e, &c, id, Some(f));
        let i = c.inner.borrow();
        assert_eq!(i.project.media[&id].crop, library_crop(&e, id));
    }

    #[test]
    fn undo_does_not_write_rotation_back() {
        let e = env();
        let (c, id, told) = setup(&e);
        let before = e.library.catalogue().get(id).unwrap().extra_rotation();
        {
            let mut i = c.inner.borrow_mut();
            let mut r = i.project.media[&id].clone();
            r.rotate = Quarter::Cw90;
            i.apply(Command::UpdateMedia { refs: vec![r] });
            i.undo();
            i.redo();
            i.undo();
        }
        let cat = e.library.catalogue();
        assert_eq!(cat.get(id).unwrap().extra_rotation(), before);
        assert!(told.borrow().is_empty(), "no crop changed");
    }

    #[test]
    fn reopening_after_undo_keeps_the_old_crop() {
        let e = env();
        let (c, id, _) = setup(&e);
        let a = area(2_000, 3_000);
        set_crop(&e, &c, id, Some(a));
        set_crop(&e, &c, id, Some(area(1_000, 1_000)));
        c.inner.borrow_mut().undo();
        let mut reopened = c.inner.borrow().project.clone();
        reopened.media.get_mut(&id).unwrap().crop = None;
        let cat = e.library.catalogue();
        editor_view::adopt_library_fixes(&mut reopened, |m| {
            cat.get(m)
                .ok()
                .as_ref()
                .and_then(editor_view::media_ref_for)
        });
        assert_eq!(reopened.media[&id].crop, Some(a));
    }

    #[test]
    fn the_library_is_told_which_photos_changed() {
        let e = env();
        let (c, id, told) = setup(&e);
        set_crop(&e, &c, id, Some(area(1_000, 1_000)));
        assert!(told.borrow().is_empty(), "setting is not restoring");
        c.inner.borrow_mut().undo();
        assert_eq!(*told.borrow(), vec![vec![id]]);
        c.inner.borrow_mut().redo();
        assert_eq!(told.borrow().len(), 2);
    }
}
