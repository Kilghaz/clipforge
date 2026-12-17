//! Crop area and cleaned copy write-back to the library on undo and redo
//! (#26, #36), and the start-up sweep of cleaned pictures. Part of
//! `editor_ui`; works on the same `Inner` state.

use std::collections::{BTreeMap, HashSet};
use std::ffi::OsString;
use std::path::Path;
use std::sync::Arc;
use std::time::SystemTime;

use clipforge_core::{MediaId, MediaRef};
use clipforge_jobs::Priority;
use tracing::warn;

use super::Inner;
use crate::editor_view;

impl Inner {
    /// After an undo or redo: the crop areas and cleaned copies that differ
    /// from `before` go to the library too, so they stay after the project is
    /// closed and reopened (and show in the library). Rotation and date fixes
    /// are not written back. The library's "fixed" hook does not fire (no new
    /// edit appears); `fixes_restored` tells the library view instead.
    pub(super) fn write_fixes_back(&mut self, before: &BTreeMap<MediaId, MediaRef>) {
        let changes = editor_view::fix_changes(before, &self.project.media);
        if changes.is_empty() {
            return;
        }
        for c in &changes {
            if let Some(crop) = c.crop
                && let Err(e) = self.library.catalogue().set_crop(&[c.id], crop)
            {
                warn!(id = %c.id, error = %e, "could not write the restored crop area to the library");
            }
            if let Some(cleaned) = &c.cleaned
                && let Err(e) = self.library.set_cleaned(&[c.id], cleaned.as_deref())
            {
                warn!(id = %c.id, error = %e, "could not write the restored cleaned copy to the library");
            }
        }
        // A restored cleaned copy changes the picture itself: the editor's
        // decoded still and strip thumbnail show the old one.
        for c in changes.iter().filter(|c| c.cleaned.is_some()) {
            self.strip_thumbs.remove(&c.id);
            self.preview.stills.remove(&self.scheduler, c.id);
        }
        if let Some(hook) = &self.fixes_restored {
            hook(changes.into_iter().map(|c| c.id).collect());
        }
    }

    /// Start-up: delete cleaned pictures nothing refers to (a removal that
    /// was never kept, a deleted project). Off the UI thread, idle. Kept: the
    /// library's, every saved project's and the autosave's, the open project's
    /// (as of now), and every file written after this call (undo, redo and a
    /// save whose library entry is still on its way). If a project cannot be
    /// read, or the library cannot be asked, nothing is deleted.
    pub(super) fn sweep_cleaned(&self) {
        let started = SystemTime::now();
        let dir = self.dirs.data.join(crate::retouch_run::CLEANED_FOLDER);
        let projects = self.store.new_path().parent().map(Path::to_path_buf);
        let Some(projects) = projects else {
            return;
        };
        let autosave = self.dirs.data.join(crate::session::SESSION_FILE);
        let library = Arc::clone(&self.library);
        let mut known: HashSet<OsString> = self
            .project
            .media
            .values()
            .filter_map(|m| m.cleaned.as_deref()?.file_name().map(OsString::from))
            .collect();
        self.scheduler
            .submit(Priority::Idle, "cleaned-sweep", move |_| {
                let Some(saved) = crate::sweep::cleaned_names_in_projects(&projects, &autosave)
                else {
                    return Ok(());
                };
                known.extend(saved);
                match library.catalogue().cleaned_paths() {
                    Ok(paths) => known.extend(
                        paths
                            .iter()
                            .filter_map(|p| p.file_name().map(OsString::from)),
                    ),
                    Err(e) => {
                        warn!(error = %e, "cannot list the cleaned pictures; keeping them all");
                        return Ok(());
                    }
                }
                crate::sweep::sweep_cleaned_folder(&dir, &known, started);
                Ok(())
            });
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
        c.connect_fixes_restored(Rc::new(move |ids| t.borrow_mut().push(ids)));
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

    /// What the removal window does on Save: the library stores the cleaned
    /// file, then tells the editor with the record's reference.
    fn set_cleaned(
        env: &TestEnv,
        c: &EditorController,
        id: MediaId,
        path: Option<&std::path::Path>,
    ) {
        env.library.set_cleaned(&[id], path).unwrap();
        let r = editor_view::media_ref_for(&env.library.catalogue().get(id).unwrap()).unwrap();
        c.media_fixed_handle()(vec![r]);
    }

    fn library_cleaned(env: &TestEnv, id: MediaId) -> Option<std::path::PathBuf> {
        env.library.catalogue().get(id).unwrap().organise.cleaned
    }

    fn cleaned_file(env: &TestEnv) -> std::path::PathBuf {
        let p = env.dirs.data.join("cleaned-fixture.png");
        std::fs::copy(crate::test_support::fixture("photo_portrait.png"), &p).unwrap();
        p
    }

    #[test]
    fn undo_and_redo_write_the_cleaned_copy_back() {
        let e = env();
        let (c, id, told) = setup(&e);
        let file = cleaned_file(&e);
        set_cleaned(&e, &c, id, Some(&file));
        assert_eq!(library_cleaned(&e, id).as_deref(), Some(file.as_path()));
        c.inner.borrow_mut().undo();
        assert_eq!(library_cleaned(&e, id), None);
        assert_eq!(told.borrow().last(), Some(&vec![id]), "the badge refreshes");
        c.inner.borrow_mut().redo();
        assert_eq!(library_cleaned(&e, id).as_deref(), Some(file.as_path()));
    }

    #[test]
    fn reopening_after_undo_does_not_adopt_the_cleaned_file() {
        let e = env();
        let (c, id, _) = setup(&e);
        set_cleaned(&e, &c, id, Some(&cleaned_file(&e)));
        c.inner.borrow_mut().undo();
        let mut reopened = c.inner.borrow().project.clone();
        let cat = e.library.catalogue();
        editor_view::adopt_library_fixes(&mut reopened, |m| {
            cat.get(m)
                .ok()
                .as_ref()
                .and_then(editor_view::media_ref_for)
        });
        assert_eq!(reopened.media[&id].cleaned, None);
    }

    #[test]
    fn a_changed_cleaned_copy_evicts_the_decoded_still() {
        let e = env();
        let (c, id, _) = setup(&e);
        let stills = c.inner.borrow().preview.stills.clone();
        let path = crate::test_support::fixture("photo_landscape.jpg");
        stills.load(&e.scheduler, id, path, Priority::Interactive);
        e.run_jobs();
        assert!(stills.get(id).is_some());
        set_cleaned(&e, &c, id, Some(&cleaned_file(&e)));
        assert!(stills.get(id).is_none());
    }

    #[test]
    fn undo_and_redo_evict_the_still_and_the_strip_thumbnail() {
        let e = env();
        let (c, id, _) = setup(&e);
        set_cleaned(&e, &c, id, Some(&cleaned_file(&e)));
        let stills = c.inner.borrow().preview.stills.clone();
        let reload = |c: &EditorController| {
            let path = crate::test_support::fixture("photo_landscape.jpg");
            stills.load(&e.scheduler, id, path, Priority::Interactive);
            e.run_jobs();
            c.inner
                .borrow_mut()
                .strip_thumbs
                .insert(id, slint::Image::default(), 1);
            assert!(stills.get(id).is_some());
        };
        reload(&c);
        c.inner.borrow_mut().undo();
        assert!(stills.get(id).is_none(), "undo");
        assert!(!c.inner.borrow().strip_thumbs.contains(&id), "undo");
        reload(&c);
        c.inner.borrow_mut().redo();
        assert!(stills.get(id).is_none(), "redo");
        assert!(!c.inner.borrow().strip_thumbs.contains(&id), "redo");
    }

    fn old_png(dir: &Path, name: &str) -> std::path::PathBuf {
        let p = dir.join(name);
        let f = std::fs::File::create(&p).unwrap();
        f.set_modified(SystemTime::now() - std::time::Duration::from_secs(3_600))
            .unwrap();
        p
    }

    /// The editor, a cleaned folder with one old file per name, and the
    /// projects folder of the store.
    fn sweep_setup(
        e: &TestEnv,
        names: &[&str],
    ) -> (
        EditorController,
        MediaId,
        std::path::PathBuf,
        std::path::PathBuf,
    ) {
        let (c, id, _) = setup(e);
        let dir = e.dirs.data.join(crate::retouch_run::CLEANED_FOLDER);
        std::fs::create_dir_all(&dir).unwrap();
        for n in names {
            old_png(&dir, n);
        }
        let projects = c
            .inner
            .borrow()
            .store
            .new_path()
            .parent()
            .unwrap()
            .to_path_buf();
        std::fs::create_dir_all(&projects).unwrap();
        (c, id, dir, projects)
    }

    fn present(dir: &Path) -> Vec<String> {
        let mut v: Vec<String> = std::fs::read_dir(dir)
            .unwrap()
            .map(|f| f.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        v.sort();
        v
    }

    fn project_json(cleaned: &Path, id: MediaId) -> String {
        let mut p = clipforge_core::Project::new();
        let mut r = clipforge_core::MediaRef::new(id, clipforge_core::RefKind::Photo, "/a.jpg");
        r.cleaned = Some(cleaned.to_path_buf());
        p.media.insert(id, r);
        p.clips.push(clipforge_core::Clip::photo(
            id,
            p.settings.default_photo_duration,
        ));
        p.to_json().unwrap()
    }

    #[test]
    fn the_sweep_keeps_what_the_library_projects_autosave_and_editor_name() {
        let e = env();
        let (c, id, dir, projects) = sweep_setup(
            &e,
            &[
                "lib.png",
                "proj.png",
                "auto.png",
                "open.png",
                "stale.png",
                "x.txt",
            ],
        );
        e.library
            .set_cleaned(&[id], Some(&dir.join("lib.png")))
            .unwrap();
        std::fs::write(
            projects.join("p.clipforge.json"),
            project_json(&dir.join("proj.png"), id),
        )
        .unwrap();
        std::fs::write(
            e.dirs.data.join(crate::session::SESSION_FILE),
            project_json(&dir.join("auto.png"), id),
        )
        .unwrap();
        c.inner
            .borrow_mut()
            .project
            .media
            .get_mut(&id)
            .unwrap()
            .cleaned = Some(dir.join("open.png"));
        c.inner.borrow().sweep_cleaned();
        e.run_jobs();
        assert_eq!(
            present(&dir),
            ["auto.png", "lib.png", "open.png", "proj.png", "x.txt"]
        );
    }

    #[test]
    fn the_sweep_deletes_nothing_when_a_project_is_unreadable() {
        let e = env();
        let (c, _, dir, projects) = sweep_setup(&e, &["a.png", "b.png"]);
        std::fs::write(projects.join("bad.clipforge.json"), "{").unwrap();
        c.inner.borrow().sweep_cleaned();
        e.run_jobs();
        assert_eq!(present(&dir), ["a.png", "b.png"]);
    }

    #[test]
    fn the_sweep_never_deletes_a_file_written_after_it_was_queued() {
        let e = env();
        let (c, _, dir, _) = sweep_setup(&e, &["old.png"]);
        c.inner.borrow().sweep_cleaned();
        std::fs::write(dir.join("new.png"), b"x").unwrap();
        e.run_jobs();
        assert_eq!(present(&dir), ["new.png"]);
    }
}
