//! Start-up sweeps of app-owned folders: files nothing refers to any more.

use std::collections::HashSet;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use tracing::{info, warn};

/// Deletes files in `dir` that `known` does not claim (output of a run that
/// crashed or was never kept). Subfolders are left alone.
pub(crate) fn sweep_unknown(dir: &Path, known: &dyn Fn(&Path) -> bool) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let stale: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.is_file() && !known(p))
        .collect();
    if !stale.is_empty() {
        info!(files = stale.len(), dir = %dir.display(), "removing unused files");
        clipforge_online::remove_files(&stale);
    }
}

/// The file names of every cleaned picture the project files in `projects`
/// and the autosave refer to. Only "does not exist" means "none"; any other
/// read or parse failure is `None` and nothing may be deleted then.
pub(crate) fn cleaned_names_in_projects(
    projects: &Path,
    autosave: &Path,
) -> Option<HashSet<OsString>> {
    let mut found = HashSet::new();
    let mut add = |p: &clipforge_core::project::Project| {
        found.extend(
            p.media
                .values()
                .filter_map(|m| m.cleaned.as_deref()?.file_name().map(OsString::from)),
        );
    };
    match std::fs::read_dir(projects) {
        Ok(entries) => {
            for entry in entries {
                let path = match entry {
                    Ok(e) => e.path(),
                    Err(e) => {
                        warn!(error = %e, "cannot list the projects; keeping every cleaned file");
                        return None;
                    }
                };
                let is_project = path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.ends_with(".clipforge.json"));
                if !is_project {
                    continue;
                }
                let project = std::fs::read_to_string(&path)
                    .map_err(|e| e.to_string())
                    .and_then(|t| {
                        clipforge_core::project::Project::from_json(&t).map_err(|e| e.to_string())
                    });
                match project {
                    Ok(p) => add(&p),
                    Err(e) => {
                        warn!(file = %path.display(), error = %e, "cannot read a project; keeping every cleaned file");
                        return None;
                    }
                }
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => {
            warn!(error = %e, "cannot read the projects folder; keeping every cleaned file");
            return None;
        }
    }
    match std::fs::read_to_string(autosave) {
        Ok(text) => match crate::session::Session::decode(&text) {
            Some((_, p)) => add(&p),
            None => {
                warn!("cannot read the autosave; keeping every cleaned file");
                return None;
            }
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => {
            warn!(error = %e, "cannot read the autosave; keeping every cleaned file");
            return None;
        }
    }
    Some(found)
}

/// How far a file's modification time may lag behind the clock.
const CLOCK_SLACK: std::time::Duration = std::time::Duration::from_secs(2);

/// Deletes the `*.png` files in `dir` that `known` (file names) does not
/// name and that are older than `started`: nothing written during this
/// session (a save whose library entry is not there yet, a copy only undo
/// refers to) is touched. A file without a modification time stays. Other
/// files are not ours and stay. File times can trail the clock (Windows
/// stamps from a coarser time source), so only files older than `started`
/// minus [`CLOCK_SLACK`] count as old.
pub(crate) fn sweep_cleaned_folder(dir: &Path, known: &HashSet<OsString>, started: SystemTime) {
    let started = started.checked_sub(CLOCK_SLACK).unwrap_or(started);
    sweep_unknown(dir, &|p| {
        if p.extension().and_then(|e| e.to_str()) != Some("png") {
            return true;
        }
        if p.file_name().is_some_and(|n| known.contains(n)) {
            return true;
        }
        let older = std::fs::metadata(p)
            .and_then(|m| m.modified())
            .is_ok_and(|t| t < started);
        !older
    });
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    fn track(dir: &Path, name: &str) -> PathBuf {
        let p = dir.join(name);
        std::fs::write(&p, b"audio").unwrap();
        p
    }

    #[test]
    fn sweep_deletes_only_unknown_files() {
        let dir = tempfile::tempdir().unwrap();
        let known = track(dir.path(), "added.mp3");
        let stale = track(dir.path(), "crashed.mp3");
        std::fs::create_dir(dir.path().join("sub")).unwrap();
        let keep = known.clone();
        sweep_unknown(dir.path(), &move |p| p == keep);
        assert!(known.exists());
        assert!(!stale.exists());
        assert!(dir.path().join("sub").exists());
        // A missing folder is fine.
        sweep_unknown(&dir.path().join("missing"), &|_| false);
    }

    fn future() -> SystemTime {
        SystemTime::now() + std::time::Duration::from_secs(60)
    }

    fn names(list: &[&str]) -> HashSet<OsString> {
        list.iter().map(OsString::from).collect()
    }

    #[test]
    fn cleaned_sweep_considers_only_unreferenced_old_pngs() {
        let dir = tempfile::tempdir().unwrap();
        let kept = track(dir.path(), "a.png");
        let stale = track(dir.path(), "b.png");
        let other = track(dir.path(), "notes.txt");
        sweep_cleaned_folder(dir.path(), &names(&["a.png"]), future());
        assert!(kept.exists());
        assert!(!stale.exists());
        assert!(other.exists());
    }

    #[test]
    fn cleaned_sweep_keeps_files_written_since_it_started() {
        let dir = tempfile::tempdir().unwrap();
        let started = SystemTime::now() - std::time::Duration::from_secs(60);
        let fresh = track(dir.path(), "new.png");
        sweep_cleaned_folder(dir.path(), &names(&[]), started);
        assert!(fresh.exists());
    }

    #[test]
    fn cleaned_sweep_keeps_files_stamped_just_before_it_started() {
        // Windows may stamp a file written right after `started` with a
        // slightly earlier time.
        let dir = tempfile::tempdir().unwrap();
        let started = SystemTime::now();
        let fresh = track(dir.path(), "new.png");
        std::fs::File::options()
            .write(true)
            .open(&fresh)
            .unwrap()
            .set_modified(started - std::time::Duration::from_secs(1))
            .unwrap();
        sweep_cleaned_folder(dir.path(), &names(&[]), started);
        assert!(fresh.exists());
    }

    fn project_with(cleaned: &str) -> String {
        let mut p = clipforge_core::project::Project::new();
        let id = clipforge_core::MediaId::new();
        let mut r =
            clipforge_core::MediaRef::new(id, clipforge_core::project::RefKind::Photo, "/a.jpg");
        r.cleaned = Some(cleaned.into());
        p.media.insert(id, r);
        p.clips.push(clipforge_core::project::Clip::photo(
            id,
            p.settings.default_photo_duration,
        ));
        p.to_json().unwrap()
    }

    #[test]
    fn project_files_and_the_autosave_name_their_cleaned_files() {
        let dir = tempfile::tempdir().unwrap();
        let projects = dir.path().join("projects");
        std::fs::create_dir(&projects).unwrap();
        let autosave = dir.path().join("autosave.clipforge.json");
        std::fs::write(
            projects.join("t.clipforge.json"),
            project_with("/d/cleaned/x.png"),
        )
        .unwrap();
        std::fs::write(projects.join("index.json"), "not a project").unwrap();
        std::fs::write(&autosave, project_with("/d/cleaned/y.png")).unwrap();
        let found = cleaned_names_in_projects(&projects, &autosave).unwrap();
        assert_eq!(found, names(&["x.png", "y.png"]));
        // Nothing saved yet is fine.
        let none = cleaned_names_in_projects(&dir.path().join("gone"), &dir.path().join("none"));
        assert_eq!(none, Some(HashSet::new()));
    }

    #[test]
    fn an_unreadable_project_or_autosave_keeps_everything() {
        let dir = tempfile::tempdir().unwrap();
        let projects = dir.path().join("projects");
        std::fs::create_dir(&projects).unwrap();
        let autosave = dir.path().join("autosave.clipforge.json");
        std::fs::write(projects.join("bad.clipforge.json"), "{").unwrap();
        assert!(cleaned_names_in_projects(&projects, &autosave).is_none());
        std::fs::remove_file(projects.join("bad.clipforge.json")).unwrap();
        std::fs::write(&autosave, "{").unwrap();
        assert!(cleaned_names_in_projects(&projects, &autosave).is_none());
        // A path that is a file, not a folder: not "missing", so keep all.
        assert!(cleaned_names_in_projects(&autosave, &dir.path().join("x")).is_none());
    }
}
