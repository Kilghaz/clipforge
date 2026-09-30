//! The app-managed projects folder (ADR-0014): where projects are saved,
//! the summaries the project browser shows, and what happens at startup.
//! File IO only; no Slint here.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use clipforge_core::{MediaId, Project};
use serde::{Deserialize, Serialize};

const EXTENSION: &str = ".clipforge.json";
const INDEX: &str = "index.json";

/// What the browser shows about one project.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Summary {
    /// File modification time the summary was read at (cache key).
    pub mtime_ms: i64,
    pub title: String,
    /// The event date, or the earliest capture date when none is set.
    pub event_date_ms: Option<i64>,
    pub created_at_ms: i64,
    pub modified_at_ms: i64,
    pub clips: usize,
    /// Length of the show in milliseconds.
    pub length_ms: i64,
    /// First photo or video, for the cover.
    pub cover: Option<MediaId>,
}

impl Summary {
    #[must_use]
    pub(crate) fn of(project: &Project, mtime_ms: i64) -> Summary {
        let length = clipforge_core::timeline::total_duration(&project.clips);
        Summary {
            mtime_ms,
            title: project.name.clone(),
            event_date_ms: project
                .event_date_ms
                .or_else(|| project.earliest_capture_ms()),
            created_at_ms: project.created_at_ms,
            modified_at_ms: project.modified_at_ms,
            clips: project.clips.len(),
            #[allow(clippy::cast_possible_truncation)]
            length_ms: (length.as_seconds_f64() * 1000.0).round() as i64,
            // The first picture: a clip's, or a collage's first cell.
            cover: project
                .clips
                .iter()
                .find_map(|c| c.media_ids().first().copied()),
        }
    }
}

/// A project in the folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Entry {
    pub path: PathBuf,
    pub summary: Summary,
}

/// Sort orders of the browser, in the picker's order.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum SortBy {
    Modified,
    EventDate,
    Title,
    Created,
}

impl SortBy {
    #[must_use]
    pub(crate) fn from_index(i: i32) -> SortBy {
        match i {
            1 => SortBy::EventDate,
            2 => SortBy::Title,
            3 => SortBy::Created,
            _ => SortBy::Modified,
        }
    }
}

/// Entries whose title contains `query` (any case), sorted: dates newest
/// first, titles A to Z (untitled last).
#[must_use]
pub(crate) fn filter_sort(entries: &[Entry], query: &str, sort: SortBy) -> Vec<Entry> {
    let q = query.trim().to_lowercase();
    let mut out: Vec<Entry> = entries
        .iter()
        .filter(|e| q.is_empty() || e.summary.title.to_lowercase().contains(&q))
        .cloned()
        .collect();
    match sort {
        SortBy::Modified => out.sort_by_key(|e| std::cmp::Reverse(e.summary.modified_at_ms)),
        SortBy::Created => out.sort_by_key(|e| std::cmp::Reverse(e.summary.created_at_ms)),
        SortBy::EventDate => out.sort_by_key(|e| std::cmp::Reverse(e.summary.event_date_ms)),
        SortBy::Title => out.sort_by_key(|e| {
            let t = e.summary.title.to_lowercase();
            (t.is_empty(), t)
        }),
    }
    out
}

/// What to show at startup.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum Startup {
    /// Reopen the last session's project.
    Resume,
    /// Nothing to reopen: show the project browser (with an empty project
    /// behind it).
    Browser,
}

/// The last session's project is reopened if its file still exists, or if
/// it was never saved but has content; otherwise the browser shows.
#[must_use]
pub(crate) fn startup(session: Option<(&Option<PathBuf>, &Project)>) -> Startup {
    match session {
        Some((Some(path), _)) if path.is_file() => Startup::Resume,
        Some((None, p)) if !is_empty(p) => Startup::Resume,
        _ => Startup::Browser,
    }
}

/// Nothing worth keeping yet (a new project is saved once it has content).
#[must_use]
pub(crate) fn is_empty(p: &Project) -> bool {
    p.clips.is_empty() && p.texts.is_empty() && p.music.songs.is_empty() && p.name.is_empty()
}

pub(crate) struct ProjectStore {
    dir: PathBuf,
}

impl ProjectStore {
    pub(crate) fn new(dir: PathBuf) -> std::io::Result<Self> {
        std::fs::create_dir_all(&dir)?;
        Ok(ProjectStore { dir })
    }

    /// Used when the folder cannot be created: saving fails later with a
    /// message instead of the app refusing to start.
    #[must_use]
    pub(crate) fn fallback(dir: PathBuf) -> Self {
        ProjectStore { dir }
    }

    /// A fresh file name in the folder.
    #[must_use]
    pub(crate) fn new_path(&self) -> PathBuf {
        self.dir
            .join(format!("{}{EXTENSION}", uuid::Uuid::new_v4().simple()))
    }

    #[must_use]
    pub(crate) fn is_managed(&self, path: &Path) -> bool {
        path.parent() == Some(self.dir.as_path())
    }

    /// Writes the project (created / modified dates set) atomically.
    pub(crate) fn save(
        &self,
        path: &Path,
        project: &mut Project,
        now_ms: i64,
    ) -> Result<(), String> {
        if project.created_at_ms == 0 {
            project.created_at_ms = now_ms;
        }
        project.modified_at_ms = now_ms;
        let json = project.to_json().map_err(|e| e.to_string())?;
        let tmp = path.with_extension("tmp");
        std::fs::write(&tmp, json)
            .and_then(|()| std::fs::rename(&tmp, path))
            .map_err(|e| e.to_string())
    }

    /// Copies a project file from elsewhere into the folder.
    pub(crate) fn import(&self, outside: &Path, now_ms: i64) -> Result<PathBuf, String> {
        let text = std::fs::read_to_string(outside).map_err(|e| e.to_string())?;
        let mut project = Project::from_json(&text).map_err(|e| e.to_string())?;
        if project.name.is_empty()
            && let Some(stem) = outside.file_name().and_then(|n| n.to_str())
        {
            project.name = stem
                .trim_end_matches(EXTENSION)
                .trim_end_matches(".json")
                .to_owned();
        }
        let path = self.new_path();
        self.save(&path, &mut project, now_ms)?;
        Ok(path)
    }

    /// A copy of a project with a new title; returns its path.
    pub(crate) fn duplicate(
        &self,
        path: &Path,
        title: &str,
        now_ms: i64,
    ) -> Result<PathBuf, String> {
        let text = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
        let mut project = Project::from_json(&text).map_err(|e| e.to_string())?;
        project.name = title.to_owned();
        project.created_at_ms = 0;
        let copy = self.new_path();
        self.save(&copy, &mut project, now_ms)?;
        Ok(copy)
    }

    /// Renames a project in its file.
    pub(crate) fn rename(&self, path: &Path, title: &str, now_ms: i64) -> Result<(), String> {
        let text = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
        let mut project = Project::from_json(&text).map_err(|e| e.to_string())?;
        project.name = title.trim().to_owned();
        self.save(path, &mut project, now_ms)
    }

    pub(crate) fn delete(&self, path: &Path) -> std::io::Result<()> {
        if !self.is_managed(path) {
            return Err(std::io::Error::other("not in the projects folder"));
        }
        std::fs::remove_file(path)
    }

    /// Every project with its summary. Summaries come from the index and
    /// are read again only for files that changed.
    #[must_use]
    pub(crate) fn list(&self) -> Vec<Entry> {
        let index_path = self.dir.join(INDEX);
        let mut index: BTreeMap<String, Summary> = std::fs::read_to_string(&index_path)
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default();
        let mut changed = false;
        let mut out = Vec::new();
        let mut seen = Vec::new();
        let Ok(dir) = std::fs::read_dir(&self.dir) else {
            return out;
        };
        for entry in dir.flatten() {
            let path = entry.path();
            let Some(name) = path.file_name().and_then(|n| n.to_str()).map(str::to_owned) else {
                continue;
            };
            if !name.ends_with(EXTENSION) {
                continue;
            }
            let mtime = entry
                .metadata()
                .ok()
                .and_then(|m| m.modified().ok())
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX));
            let summary = match index.get(&name) {
                Some(s) if s.mtime_ms == mtime => s.clone(),
                _ => {
                    let Some(s) = std::fs::read_to_string(&path)
                        .ok()
                        .and_then(|t| Project::from_json(&t).ok())
                        .map(|p| Summary::of(&p, mtime))
                    else {
                        continue;
                    };
                    index.insert(name.clone(), s.clone());
                    changed = true;
                    s
                }
            };
            seen.push(name);
            out.push(Entry { path, summary });
        }
        let before = index.len();
        index.retain(|k, _| seen.contains(k));
        if (changed || index.len() != before)
            && let Ok(json) = serde_json::to_string(&index)
        {
            let _ = std::fs::write(&index_path, json);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use clipforge_core::{Clip, MediaRef, RefKind, Ticks};

    fn project(title: &str, clips: usize) -> Project {
        let mut p = Project::new();
        p.name = title.into();
        let m = MediaRef {
            id: MediaId::new(),
            kind: RefKind::Photo,
            path: "/p.jpg".into(),
            fingerprint_hash: 1,
            size: 1,
            pixel_size: Some((10, 10)),
            duration: None,
            captured_at_ms: Some(1_000),
            hdr: false,
            name: "p".into(),
            rotate: Default::default(),
            focus: None,
        };
        p.media.insert(m.id, m.clone());
        for _ in 0..clips {
            p.clips.push(Clip::photo(m.id, Ticks::from_seconds(2)));
        }
        p
    }

    #[test]
    fn saved_projects_list_with_summaries_and_follow_changes() {
        let dir = tempfile::tempdir().unwrap();
        let store = ProjectStore::new(dir.path().join("projects")).unwrap();
        let path = store.new_path();
        assert!(store.is_managed(&path));
        let mut p = project("Italy", 3);
        store.save(&path, &mut p, 50).unwrap();
        assert_eq!((p.created_at_ms, p.modified_at_ms), (50, 50));
        let list = store.list();
        assert_eq!(list.len(), 1);
        let s = &list[0].summary;
        assert_eq!(s.title, "Italy");
        assert_eq!(s.clips, 3);
        assert_eq!(s.length_ms, 6_000);
        assert_eq!(
            s.event_date_ms,
            Some(1_000),
            "earliest capture as suggestion"
        );
        assert!(s.cover.is_some());
        assert!(dir.path().join("projects/index.json").is_file());
        // Changed file: read again (mtime differs after a rename).
        std::thread::sleep(std::time::Duration::from_millis(20));
        store.rename(&path, "  Rome ", 60).unwrap();
        let s = &store.list()[0].summary;
        assert_eq!(s.title, "Rome");
        assert_eq!((s.created_at_ms, s.modified_at_ms), (50, 60));
    }

    #[test]
    fn import_duplicate_and_delete() {
        let dir = tempfile::tempdir().unwrap();
        let store = ProjectStore::new(dir.path().join("projects")).unwrap();
        let outside = dir.path().join("Holiday.clipforge.json");
        std::fs::write(&outside, project("", 1).to_json().unwrap()).unwrap();
        let imported = store.import(&outside, 5).unwrap();
        assert!(store.is_managed(&imported));
        assert!(outside.is_file(), "the original stays");
        let copy = store.duplicate(&imported, "Holiday (copy)", 7).unwrap();
        let titles: Vec<String> = filter_sort(&store.list(), "", SortBy::Title)
            .into_iter()
            .map(|e| e.summary.title)
            .collect();
        assert_eq!(titles, ["Holiday", "Holiday (copy)"]);
        store.delete(&copy).unwrap();
        assert_eq!(store.list().len(), 1);
        assert!(store.delete(&outside).is_err(), "only files in the folder");
    }

    #[test]
    fn search_and_sort() {
        let e = |title: &str, modified: i64, event: Option<i64>| Entry {
            path: PathBuf::from(title),
            summary: Summary {
                mtime_ms: 0,
                title: title.into(),
                event_date_ms: event,
                created_at_ms: modified,
                modified_at_ms: modified,
                clips: 0,
                length_ms: 0,
                cover: None,
            },
        };
        let all = vec![
            e("b trip", 1, Some(9)),
            e("A walk", 3, None),
            e("", 2, Some(5)),
        ];
        let t = |v: Vec<Entry>| v.into_iter().map(|e| e.summary.title).collect::<Vec<_>>();
        assert_eq!(
            t(filter_sort(&all, "", SortBy::Modified)),
            ["A walk", "", "b trip"]
        );
        assert_eq!(
            t(filter_sort(&all, "", SortBy::Title)),
            ["A walk", "b trip", ""]
        );
        assert_eq!(
            t(filter_sort(&all, "", SortBy::EventDate)),
            ["b trip", "", "A walk"]
        );
        assert_eq!(t(filter_sort(&all, "TRIP", SortBy::Modified)), ["b trip"]);
    }

    #[test]
    fn startup_reopens_only_what_still_exists() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a.clipforge.json");
        std::fs::write(&file, "{}").unwrap();
        let empty = Project::new();
        let full = project("", 1);
        assert_eq!(startup(None), Startup::Browser);
        assert_eq!(
            startup(Some((&Some(file.clone()), &empty))),
            Startup::Resume
        );
        assert_eq!(
            startup(Some((&Some(dir.path().join("gone.clipforge.json")), &full))),
            Startup::Browser,
            "deleted"
        );
        assert_eq!(
            startup(Some((&None, &full))),
            Startup::Resume,
            "unsaved work"
        );
        assert_eq!(startup(Some((&None, &empty))), Startup::Browser);
    }
}
