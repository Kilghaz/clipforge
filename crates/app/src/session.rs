//! The running session on disk (docs/ux/decisions/m8-crash-recovery.md):
//! the autosave envelope (project plus where it belongs and whether it has
//! unsaved changes), a marker that exists while the app runs, and crash
//! reports written by the panic hook.

use std::path::{Path, PathBuf};

use clipforge_core::Project;
use serde::{Deserialize, Serialize};

/// File names inside the data directory.
pub(crate) const SESSION_FILE: &str = "autosave.clipforge.json";
const MARKER_FILE: &str = "session.running";
const CRASH_PREFIX: &str = "crash-";

/// What the autosave holds. Older builds wrote the bare project.
#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct Session {
    /// Where the project was last opened from or saved to.
    #[serde(default)]
    pub project_path: Option<PathBuf>,
    /// The project differs from that file (or was never saved).
    #[serde(default)]
    pub unsaved: bool,
    /// Unix milliseconds of this autosave.
    #[serde(default)]
    pub saved_at_ms: i64,
    pub project: serde_json::Value,
}

impl Session {
    #[must_use]
    pub(crate) fn new(
        project: &Project,
        project_path: Option<&Path>,
        unsaved: bool,
        now_ms: i64,
    ) -> Option<Session> {
        let project = serde_json::from_str(&project.to_json().ok()?).ok()?;
        Some(Session {
            project_path: project_path.map(Path::to_path_buf),
            unsaved,
            saved_at_ms: now_ms,
            project,
        })
    }

    /// Reads an autosave, current or legacy (a bare project).
    #[must_use]
    pub(crate) fn decode(text: &str) -> Option<(Session, Project)> {
        let value: serde_json::Value = serde_json::from_str(text).ok()?;
        let session = if value
            .get("project")
            .is_some_and(serde_json::Value::is_object)
        {
            serde_json::from_value::<Session>(value).ok()?
        } else {
            Session {
                project_path: None,
                unsaved: true,
                saved_at_ms: 0,
                project: value,
            }
        };
        let project = Project::from_json(&session.project.to_string()).ok()?;
        Some((session, project))
    }

    #[must_use]
    pub(crate) fn encode(&self) -> Option<String> {
        serde_json::to_string(self).ok()
    }
}

/// Exists while the app runs; left behind by a crash.
#[derive(Debug)]
pub(crate) struct Marker {
    path: PathBuf,
}

impl Marker {
    /// Creates the marker and reports whether the previous session ended
    /// without removing it (a crash or a kill).
    pub(crate) fn acquire(dir: &Path) -> (Marker, bool) {
        let path = dir.join(MARKER_FILE);
        let crashed = path.exists();
        if let Err(e) = std::fs::write(&path, std::process::id().to_string()) {
            tracing::warn!(error = %e, "cannot write the session marker");
        }
        (Marker { path }, crashed)
    }

    /// Clean exit: the next start is not treated as a recovery.
    pub(crate) fn release(self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

/// Writes a crash report for every panic (then runs the default hook), so
/// the next start can point at it.
pub(crate) fn install_crash_reporter(dir: PathBuf) {
    let default = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let now = now_ms();
        let report = crash_report(
            &info.to_string(),
            &std::backtrace::Backtrace::force_capture().to_string(),
            now,
        );
        let _ = std::fs::write(dir.join(format!("{CRASH_PREFIX}{now}.log")), report);
        default(info);
    }));
}

fn crash_report(message: &str, backtrace: &str, now_ms: i64) -> String {
    format!(
        "ClipForge {} crashed.\nTime (Unix ms): {now_ms}\nOS: {} {}\n\n{message}\n\nBacktrace:\n{backtrace}\n",
        env!("CARGO_PKG_VERSION"),
        std::env::consts::OS,
        std::env::consts::ARCH,
    )
}

/// The newest crash report written at or after `since_ms`.
#[must_use]
pub(crate) fn latest_crash_report(dir: &Path, since_ms: i64) -> Option<PathBuf> {
    std::fs::read_dir(dir)
        .ok()?
        .filter_map(Result::ok)
        .filter_map(|e| {
            let name = e.file_name().into_string().ok()?;
            let stamp: i64 = name
                .strip_prefix(CRASH_PREFIX)?
                .strip_suffix(".log")?
                .parse()
                .ok()?;
            (stamp >= since_ms).then(|| (stamp, e.path()))
        })
        .max_by_key(|(stamp, _)| *stamp)
        .map(|(_, path)| path)
}

#[must_use]
pub(crate) fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .and_then(|d| i64::try_from(d.as_millis()).ok())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use clipforge_core::{Clip, Ticks};

    fn project() -> Project {
        let mut p = Project::new();
        p.clips.push(Clip::title(
            clipforge_core::project::TitleBackground::Blue,
            Ticks::SECOND,
        ));
        p
    }

    #[test]
    fn the_session_keeps_path_and_unsaved_state() {
        let s = Session::new(
            &project(),
            Some(Path::new("/p/trip.clipforge.json")),
            true,
            42,
        )
        .unwrap();
        let (back, p) = Session::decode(&s.encode().unwrap()).unwrap();
        assert_eq!(
            back.project_path.as_deref(),
            Some(Path::new("/p/trip.clipforge.json"))
        );
        assert!(back.unsaved);
        assert_eq!(back.saved_at_ms, 42);
        assert_eq!(p.clips.len(), 1);
    }

    #[test]
    fn a_legacy_autosave_is_a_bare_project() {
        let legacy = project().to_json().unwrap();
        let (s, p) = Session::decode(&legacy).unwrap();
        assert_eq!(s.project_path, None);
        assert!(s.unsaved, "unknown, so it counts as unsaved");
        assert_eq!(p.clips.len(), 1);
        assert!(Session::decode("not json").is_none());
        assert!(Session::decode(r#"{"project": {"nonsense": true}}"#).is_none());
    }

    #[test]
    fn a_marker_left_behind_means_the_last_session_crashed() {
        let dir = tempfile::tempdir().unwrap();
        let (first, crashed) = Marker::acquire(dir.path());
        assert!(!crashed, "first start");
        first.release();
        let (second, crashed) = Marker::acquire(dir.path());
        assert!(!crashed, "clean exit before");
        drop(second); // a crash: never released
        let (_, crashed) = Marker::acquire(dir.path());
        assert!(crashed);
    }

    #[test]
    fn the_newest_crash_report_since_the_last_autosave_is_found() {
        let dir = tempfile::tempdir().unwrap();
        for stamp in [100, 300, 200] {
            std::fs::write(dir.path().join(format!("crash-{stamp}.log")), "x").unwrap();
        }
        std::fs::write(dir.path().join("crash-oops.log"), "x").unwrap();
        assert_eq!(
            latest_crash_report(dir.path(), 150)
                .unwrap()
                .file_name()
                .unwrap(),
            "crash-300.log"
        );
        assert!(latest_crash_report(dir.path(), 400).is_none());
    }

    #[test]
    fn a_crash_report_names_version_message_and_backtrace() {
        let r = crash_report("panicked at src/x.rs:1: boom", "0: main", 7);
        assert!(r.contains(env!("CARGO_PKG_VERSION")));
        assert!(r.contains("boom") && r.contains("0: main") && r.contains("7"));
    }

    mod fuzz {
        use super::*;
        use proptest::prelude::*;

        proptest! {
            #![proptest_config(ProptestConfig {
                cases: std::env::var("PROPTEST_CASES").ok().and_then(|c| c.parse().ok()).unwrap_or(256),
                failure_persistence: None,
                ..ProptestConfig::default()
            })]

            /// A damaged autosave (crash while writing, disk errors): read or
            /// ignored, never a panic at start.
            #[test]
            fn damaged_autosaves_never_panic(cut in 0usize..600, junk in ".{0,40}") {
                let s = Session::new(&project(), Some(Path::new("/p.clipforge.json")), true, 5)
                    .unwrap()
                    .encode()
                    .unwrap();
                let end = s.char_indices().map(|(i, _)| i).nth(cut).unwrap_or(s.len());
                let _ = Session::decode(&s[..end]);
                let _ = Session::decode(&format!("{}{junk}", &s[..end]));
                let _ = Session::decode(&junk);
            }
        }
    }
}
