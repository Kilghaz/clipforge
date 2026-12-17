//! Start-up sweeps of app-owned folders: files nothing refers to any more.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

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

/// Every cleaned file the project files in `projects` refer to. `None` when
/// a project file cannot be read or parsed: then nothing may be deleted.
pub(crate) fn cleaned_in_projects(projects: &Path) -> Option<HashSet<PathBuf>> {
    let mut found = HashSet::new();
    let Ok(entries) = std::fs::read_dir(projects) else {
        return Some(found);
    };
    for path in entries.filter_map(Result::ok).map(|e| e.path()) {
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
            Ok(p) => found.extend(p.media.values().filter_map(|m| m.cleaned.clone())),
            Err(e) => {
                warn!(file = %path.display(), error = %e, "cannot read a project; keeping every cleaned file");
                return None;
            }
        }
    }
    Some(found)
}

/// Deletes the `*.png` files in `dir` that `known` does not name. Other
/// files are not ours and stay.
pub(crate) fn sweep_cleaned_folder(dir: &Path, known: &HashSet<PathBuf>) {
    sweep_unknown(dir, &|p| {
        p.extension().and_then(|e| e.to_str()) != Some("png") || known.contains(p)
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

    #[test]
    fn cleaned_sweep_considers_only_unreferenced_pngs() {
        let dir = tempfile::tempdir().unwrap();
        let kept = track(dir.path(), "a.png");
        let stale = track(dir.path(), "b.png");
        let other = track(dir.path(), "notes.txt");
        let known: HashSet<PathBuf> = [kept.clone()].into();
        sweep_cleaned_folder(dir.path(), &known);
        assert!(kept.exists());
        assert!(!stale.exists());
        assert!(other.exists());
    }

    #[test]
    fn project_files_name_their_cleaned_files() {
        let dir = tempfile::tempdir().unwrap();
        let mut p = clipforge_core::project::Project::new();
        let id = clipforge_core::MediaId::new();
        let mut r =
            clipforge_core::MediaRef::new(id, clipforge_core::project::RefKind::Photo, "/a.jpg");
        r.cleaned = Some("/data/cleaned/x.png".into());
        p.media.insert(id, r);
        p.clips.push(clipforge_core::project::Clip::photo(
            id,
            p.settings.default_photo_duration,
        ));
        std::fs::write(dir.path().join("t.clipforge.json"), p.to_json().unwrap()).unwrap();
        std::fs::write(dir.path().join("index.json"), "not a project").unwrap();
        let found = cleaned_in_projects(dir.path()).unwrap();
        assert!(found.contains(Path::new("/data/cleaned/x.png")));
        std::fs::write(dir.path().join("bad.clipforge.json"), "{").unwrap();
        assert!(cleaned_in_projects(dir.path()).is_none());
    }
}
