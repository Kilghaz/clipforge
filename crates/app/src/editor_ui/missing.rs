//! Files that moved or vanished (#43). Songs and clips point to the
//! library's current path of their media (matched by id), also while the
//! project is open: a relink in the library changes the path without an
//! undo step and without unsaved changes. Which files are missing is checked
//! by a background job (a stat per file, which can be slow on network and
//! cloud folders), on project open, whenever a path changes and when the
//! library updates an item the project uses. Part of `editor_ui`.

use std::collections::{BTreeMap, HashSet};
use std::path::PathBuf;

use clipforge_core::{MediaId, MediaRef, RefKind};
use clipforge_jobs::{JobHandle, Priority};
use crossbeam_channel::{Receiver, Sender};

use super::Inner;

type Checked = (u64, HashSet<MediaId>);

/// What the editor knows about missing files.
pub(super) struct MissingFiles {
    /// Media whose file the last finished check did not find.
    pub(super) ids: HashSet<MediaId>,
    /// The (media, path) list the last check was started for.
    asked: Vec<(MediaId, PathBuf)>,
    /// Number of the last check started; older results are dropped.
    pub(super) generation: u64,
    /// The running or queued check, cancelled when a newer one starts.
    job: Option<JobHandle>,
    tx: Sender<Checked>,
    rx: Receiver<Checked>,
}

impl MissingFiles {
    pub(super) fn new() -> MissingFiles {
        let (tx, rx) = crossbeam_channel::unbounded();
        MissingFiles {
            ids: HashSet::new(),
            asked: Vec::new(),
            generation: 0,
            job: None,
            tx,
            rx,
        }
    }
}

impl Inner {
    /// Starts a check of the project's files when their paths changed since
    /// the last one (or always with `force`). Off the UI thread.
    pub(super) fn check_missing(&mut self, force: bool) {
        let list: Vec<(MediaId, PathBuf)> = self
            .project
            .media
            .values()
            .map(|m| (m.id, m.path.clone()))
            .collect();
        if !force && list == self.missing.asked {
            return;
        }
        self.missing.asked.clone_from(&list);
        self.missing.generation += 1;
        if let Some(old) = self.missing.job.take() {
            self.scheduler.cancel(old.id);
            old.cancel();
        }
        let generation = self.missing.generation;
        let tx = self.missing.tx.clone();
        let job = self
            .scheduler
            .submit(Priority::Soon, "missing-files", move |ctx| {
                let mut gone = HashSet::new();
                for (id, path) in list {
                    ctx.check()?;
                    if !path.exists() {
                        gone.insert(id);
                    }
                }
                let _ = tx.send((generation, gone));
                Ok(())
            });
        self.missing.job = Some(job);
    }

    /// Takes the result of the latest check; `true` when the set changed.
    pub(super) fn pick_up_missing(&mut self) -> bool {
        let mut latest = None;
        for (generation, ids) in self.missing.rx.try_iter() {
            if generation == self.missing.generation {
                latest = Some(ids);
            }
        }
        match latest {
            Some(ids) if ids != self.missing.ids => {
                self.missing.ids = ids;
                true
            }
            _ => false,
        }
    }

    /// The first missing file among `ids`, if any.
    pub(super) fn missing_path(&self, ids: &[MediaId]) -> Option<&std::path::Path> {
        ids.iter()
            .find(|id| self.missing.ids.contains(id))
            .and_then(|id| self.project.media.get(id))
            .map(|m| m.path.as_path())
    }

    /// The library updated items (relinked, marked missing or found): the
    /// project follows their paths and checks its files again. Most updates
    /// are something else (a probe, a sharpness score): those whose path
    /// and missing mark agree with the project's do nothing.
    pub(super) fn library_updated(&mut self, ids: &[MediaId]) {
        let ours: Vec<MediaId> = ids
            .iter()
            .copied()
            .filter(|id| self.project.media.contains_key(id))
            .collect();
        if ours.is_empty() {
            return;
        }
        let marks_differ = {
            let cat = self.library.catalogue();
            ours.iter().any(|id| {
                cat.get(*id)
                    .is_ok_and(|r| r.organise.missing != self.missing.ids.contains(id))
            })
        };
        let moved = self.follow_library_paths(ours);
        if moved.is_empty() && !marks_differ {
            return;
        }
        self.check_missing(true);
        if moved.is_empty() {
            return;
        }
        // Sound already playing reads the old file: start it again here.
        let sounds = moved.iter().any(|id| {
            self.project
                .media
                .get(id)
                .is_some_and(|m| matches!(m.kind, RefKind::Audio | RefKind::Video))
        });
        if self.playing && sounds {
            self.preview.player.play_audio(&self.project, self.playhead);
        }
        self.preview_dirty = true;
        self.sync_all();
    }

    /// After undo or redo: references that came back (or changed path) take
    /// the library's current path again; an old step must not bring back a
    /// path the file has left.
    pub(super) fn follow_library_paths_after(&mut self, before: &BTreeMap<MediaId, MediaRef>) {
        let ids: Vec<MediaId> = self
            .project
            .media
            .values()
            .filter(|m| before.get(&m.id).is_none_or(|b| b.path != m.path))
            .map(|m| m.id)
            .collect();
        self.follow_library_paths(ids);
    }

    /// Sets the library's current path on the project's references of
    /// `ids`. Not a command: no undo step, no unsaved changes. Returns the
    /// media whose path changed.
    fn follow_library_paths(&mut self, ids: impl IntoIterator<Item = MediaId>) -> Vec<MediaId> {
        let mut moved = Vec::new();
        {
            let cat = self.library.catalogue();
            for id in ids {
                let Some(own) = self.project.media.get_mut(&id) else {
                    continue;
                };
                if let Ok(rec) = cat.get(id)
                    && rec.path != own.path
                {
                    own.path = rec.path;
                    moved.push(id);
                }
            }
        }
        for id in &moved {
            // Video readers and decoded pictures of the old file go.
            self.preview.forget_video(*id);
            self.preview.stills.remove(&self.scheduler, *id);
        }
        moved
    }
}

#[cfg(test)]
mod tests {
    use clipforge_core::{Clip, Command, Ticks};
    use slint::{ComponentHandle, Model};

    use super::*;
    use crate::editor_ui::EditorController;
    use crate::test_support::{TestEnv, env};
    use crate::ui::EditorState;

    fn s(n: i64) -> Ticks {
        Ticks::from_seconds(n)
    }

    /// Runs the check jobs and shows their result.
    fn settle(env: &TestEnv, c: &EditorController) {
        c.inner.borrow_mut().check_missing(false);
        env.run_jobs();
        let mut i = c.inner.borrow_mut();
        if i.pick_up_missing() {
            i.sync_timeline();
        }
    }

    fn move_file(env: &TestEnv, id: MediaId) -> PathBuf {
        let old = env.library.catalogue().get(id).unwrap().path;
        let dir = env.dirs.data.join("moved");
        std::fs::create_dir_all(&dir).unwrap();
        let new = dir.join(old.file_name().unwrap());
        std::fs::rename(&old, &new).unwrap();
        new
    }

    #[test]
    fn a_clip_whose_file_moved_is_missing_until_the_library_relinks_it() {
        let env = env();
        let ids = env.import(&["photo_landscape.jpg"], None);
        let id = ids[0];
        let c = env.editor();
        c.add_media_handle()(ids);
        env.run_jobs();
        c.inner.borrow_mut().select_all();
        settle(&env, &c);
        let state = env.window.global::<EditorState>();
        assert!(!state.get_clips().row_data(0).unwrap().missing);

        let new = move_file(&env, id);
        c.inner.borrow_mut().check_missing(true);
        settle(&env, &c);
        let row = state.get_clips().row_data(0).unwrap();
        assert!(row.missing, "marked on the timeline");
        assert!(row.missing_path.contains("photo_landscape.jpg"));
        c.inner.borrow().sync_inspector();
        assert_eq!(state.get_missing_count(), 1, "and in the inspector");
        assert!(state.get_missing_path().contains("photo_landscape.jpg"));

        // Imported again from its new place: the library relinks, the
        // project follows without an undo step or unsaved changes.
        let (could_undo, dirty) = {
            let i = c.inner.borrow();
            (i.history.can_undo(), i.history.is_dirty())
        };
        env.library.import(vec![new.clone()]);
        env.run_jobs();
        assert_eq!(env.library.catalogue().get(id).unwrap().path, new);
        c.library_updated_handle()(vec![id]);
        settle(&env, &c);
        {
            let i = c.inner.borrow();
            assert_eq!(i.project.media[&id].path, new);
            assert_eq!(i.history.can_undo(), could_undo, "no undo step");
            assert_eq!(i.history.is_dirty(), dirty, "no unsaved changes");
        }
        assert!(
            !state.get_clips().row_data(0).unwrap().missing,
            "found again"
        );
        c.inner.borrow().sync_inspector();
        assert_eq!(state.get_missing_count(), 0);
    }

    #[test]
    fn library_updates_without_a_move_start_no_check() {
        let env = env();
        let ids = env.import(&["photo_landscape.jpg", "photo_portrait.png"], None);
        let c = env.editor();
        c.add_media_handle()(vec![ids[0]]);
        env.run_jobs();
        settle(&env, &c);
        let generation = c.inner.borrow().missing.generation;
        // Not in the project.
        c.library_updated_handle()(vec![ids[1]]);
        // In the project, same path, same missing state (a probe, a score).
        c.library_updated_handle()(vec![ids[0]]);
        assert_eq!(c.inner.borrow().missing.generation, generation);
        // The library marks it missing: checked again.
        env.library
            .catalogue()
            .set_missing(&[ids[0]], true)
            .unwrap();
        c.library_updated_handle()(vec![ids[0]]);
        assert_eq!(c.inner.borrow().missing.generation, generation + 1);
    }

    /// A record that cannot give a whole reference (not readable without
    /// ffmpeg here) still gives its path when a project opens.
    #[test]
    fn opening_takes_the_path_of_an_unprobed_record() {
        let env = env();
        let ids = env.import(&["audio_stereo.m4a"], None);
        let id = ids[0];
        assert!(
            crate::editor_view::media_ref_for(&env.library.catalogue().get(id).unwrap()).is_none()
        );
        let new = move_file(&env, id);
        env.library.catalogue().relink(id, &new, 1).unwrap();
        let mut p = clipforge_core::Project::new();
        p.media.insert(
            id,
            MediaRef::new(id, RefKind::Audio, "/old/audio_stereo.m4a"),
        );
        crate::editor_ui::files::adopt_fixes(&mut p, &env.library);
        assert_eq!(p.media[&id].path, new);
    }

    #[test]
    fn undo_keeps_the_library_path() {
        let env = env();
        let ids = env.import(&["photo_landscape.jpg"], None);
        let id = ids[0];
        let c = env.editor();
        c.add_media_handle()(ids);
        env.run_jobs();
        {
            // An undoable change of the reference while it had the old path.
            let mut i = c.inner.borrow_mut();
            let mut r = i.project.media[&id].clone();
            r.captured_at_ms = Some(1);
            i.apply(Command::UpdateMedia { refs: vec![r] });
        }
        let new = move_file(&env, id);
        env.library.import(vec![new.clone()]);
        env.run_jobs();
        c.library_updated_handle()(vec![id]);
        c.inner.borrow_mut().undo();
        assert_eq!(c.inner.borrow().project.media[&id].path, new, "undo");
        c.inner.borrow_mut().undo();
        c.inner.borrow_mut().redo();
        assert_eq!(c.inner.borrow().project.media[&id].path, new, "re-added");
    }

    /// The reported case: a song whose file moved plays silently. Once the
    /// library knows the new place, a project opened afterwards plays it.
    #[test]
    fn a_project_opened_after_a_move_plays_the_song() {
        use crate::player::tests::{preview_mix, rms};
        let Some(env) = crate::test_support::env_with_ffmpeg() else {
            return;
        };
        let Some(cli) = clipforge_media::FfmpegCli::discover() else {
            return;
        };
        let ids = env.import(&["audio_stereo.m4a"], None);
        let id = ids[0];
        let record = env.library.catalogue().get(id).unwrap();
        let song = crate::editor_view::media_ref_for(&record).expect("a readable song");
        let c = env.editor();
        let file = env.dirs.data.join("show.clipforge");
        {
            let mut i = c.inner.borrow_mut();
            let photo = MediaRef::new(MediaId::new(), RefKind::Photo, "/p.jpg");
            i.apply(Command::InsertClips {
                entries: vec![(0, Clip::photo(photo.id, s(4)))],
                media: vec![photo],
            });
            let cmd = i.songs_command(vec![song]).unwrap();
            i.apply(cmd);
            assert!(i.write_copy(&file));
            i.new_project();
        }
        let new = move_file(&env, id);
        env.library.import(vec![new.clone()]);
        env.run_jobs();

        c.inner.borrow_mut().open_project_path(file);
        settle(&env, &c);
        let i = c.inner.borrow();
        assert_eq!(i.project.media[&id].path, new);
        assert!(!i.history.is_dirty(), "opening is not a change");
        assert!(
            rms(&preview_mix(&i.project, &cli, s(0), 0.5)) > 0.01,
            "not silent"
        );
        let block = env
            .window
            .global::<EditorState>()
            .get_song_blocks()
            .row_data(0)
            .unwrap();
        assert!(!block.missing);
    }

    #[test]
    fn a_song_with_a_missing_file_is_shown_as_missing() {
        let env = env();
        let c = env.editor();
        {
            let mut i = c.inner.borrow_mut();
            let photo = MediaRef::new(MediaId::new(), RefKind::Photo, "/p.jpg");
            i.apply(Command::InsertClips {
                entries: vec![(0, Clip::photo(photo.id, s(4)))],
                media: vec![photo],
            });
            let song = MediaRef {
                duration: Some(s(3)),
                name: "gone.mp3".into(),
                ..MediaRef::new(MediaId::new(), RefKind::Audio, "/nowhere/gone.mp3")
            };
            let cmd = i.songs_command(vec![song]).unwrap();
            i.apply(cmd);
            i.sync_all();
        }
        settle(&env, &c);
        let state = env.window.global::<EditorState>();
        let block = state.get_song_blocks().row_data(0).unwrap();
        assert!(block.missing, "song block");
        assert!(block.missing_path.contains("gone.mp3"));
        let item = state.get_songs().row_data(0).unwrap();
        assert!(item.missing, "inspector row");
        assert!(item.missing_path.contains("gone.mp3"));
    }
}
