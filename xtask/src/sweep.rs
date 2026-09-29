//! Removes build artifacts that are no longer needed from `target/`.
//!
//! Cargo never deletes anything: every change of a crate's configuration
//! (features, profile, flags) leaves the old build next to the new one, and
//! every configuration keeps its own incremental cache. Artifacts are named
//! `<name>-<16 hex hash>`; for each name this keeps the newest one and
//! everything used within `max_age`, and deletes older superseded ones
//! (in `deps/`, `.fingerprint/`, `build/` and `incremental/`). If a deleted
//! one is needed again, Cargo simply builds it again.
//!
//! Every build directory is locked with Cargo's own lock files while it is
//! swept, so a running build is never touched (the sweep waits for it).
//!
//! Std only: this file is also compiled into `crates/app/build.rs`, which
//! runs it automatically at most once a day (see [`maybe_spawn`]).

// Shared between the xtask binary and the app's build script; each uses a
// part of it.
#![allow(dead_code)]

use std::collections::HashMap;
use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// Environment variable that turns the build script into the sweeper.
pub(crate) const SWEEP_ENV: &str = "CLIPFORGE_SWEEP_ROOT";
/// Set to skip the automatic sweep.
pub(crate) const NO_SWEEP_ENV: &str = "CLIPFORGE_NO_SWEEP";
/// Artifacts older than this and superseded are removed.
pub(crate) const MAX_AGE: Duration = Duration::from_secs(7 * 24 * 3600);
const STAMP: &str = ".clipforge-sweep";
const EVERY: Duration = Duration::from_secs(24 * 3600);
const LOCKS: [&str; 3] = [".cargo-lock", ".cargo-build-lock", ".cargo-artifact-lock"];
const SUBDIRS: [&str; 4] = ["deps", ".fingerprint", "build", "incremental"];

/// What a sweep removed.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Report {
    pub(crate) entries: usize,
    pub(crate) bytes: u64,
}

/// `name` and `hash` of `<name>-<16 hex>` (followed by nothing or `.`).
fn split_hash(file_name: &str) -> Option<(&str, &str)> {
    let bytes = file_name.as_bytes();
    let mut i = 0;
    while let Some(pos) = file_name[i..].find('-') {
        let dash = i + pos;
        let hash = file_name.get(dash + 1..dash + 17)?;
        let after = bytes.get(dash + 17).copied();
        if hash.bytes().all(|b| b.is_ascii_hexdigit()) && matches!(after, None | Some(b'.')) {
            return Some((&file_name[..dash], hash));
        }
        i = dash + 1;
    }
    None
}

/// `name` and `hash` of an incremental cache directory
/// (`<name>-<base-36 hash>`, e.g. `clipforge-28z2jrhzzrs9m`).
fn split_incremental(dir_name: &str) -> Option<(&str, &str)> {
    let (name, hash) = dir_name.rsplit_once('-')?;
    (!name.is_empty()
        && (8..=20).contains(&hash.len())
        && hash
            .bytes()
            .all(|b| b.is_ascii_digit() || b.is_ascii_lowercase()))
    .then_some((name, hash))
}

/// When a build last wrote this artifact: its own time for a file, the
/// newest file inside (two levels: session dirs and their files) for a
/// directory. Directory times are not used; they change whenever entries
/// come and go.
fn newest_mtime(path: &Path) -> SystemTime {
    fn file_time(p: &Path) -> Option<SystemTime> {
        fs::symlink_metadata(p)
            .ok()
            .filter(fs::Metadata::is_file)
            .and_then(|m| m.modified().ok())
    }
    if let Some(t) = file_time(path) {
        return t;
    }
    let mut newest: Option<SystemTime> = None;
    let mut consider = |t: Option<SystemTime>| {
        if let Some(t) = t {
            newest = Some(newest.map_or(t, |n| n.max(t)));
        }
    };
    if let Ok(entries) = fs::read_dir(path) {
        for e in entries.flatten() {
            let p = e.path();
            consider(file_time(&p));
            if let Ok(inner) = fs::read_dir(&p) {
                for f in inner.flatten() {
                    consider(file_time(&f.path()));
                }
            }
        }
    }
    newest.unwrap_or_else(|| {
        fs::symlink_metadata(path)
            .and_then(|m| m.modified())
            .unwrap_or(SystemTime::UNIX_EPOCH)
    })
}

fn size_of(path: &Path) -> u64 {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return 0;
    };
    if meta.is_dir() {
        fs::read_dir(path)
            .map(|es| es.flatten().map(|e| size_of(&e.path())).sum())
            .unwrap_or(0)
    } else {
        meta.len()
    }
}

/// Sweeps one directory of `<name>-<hash>` entries.
fn sweep_dir(
    dir: &Path,
    split: fn(&str) -> Option<(&str, &str)>,
    max_age: Duration,
    now: SystemTime,
    report: &mut Report,
) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    // name -> hash -> (newest mtime, paths)
    let mut groups: HashMap<String, HashMap<String, (SystemTime, Vec<PathBuf>)>> = HashMap::new();
    for e in entries.flatten() {
        let file_name = e.file_name().to_string_lossy().into_owned();
        let Some((name, hash)) = split(&file_name) else {
            continue;
        };
        let path = e.path();
        let t = newest_mtime(&path);
        let unit = groups
            .entry(name.trim_start_matches("lib").to_owned())
            .or_default()
            .entry(hash.to_owned())
            .or_insert((SystemTime::UNIX_EPOCH, Vec::new()));
        unit.0 = unit.0.max(t);
        unit.1.push(path);
    }
    for hashes in groups.into_values() {
        let newest = hashes.values().map(|(t, _)| *t).max();
        for (t, paths) in hashes.into_values() {
            let old = now.duration_since(t).is_ok_and(|age| age > max_age);
            if Some(t) == newest || !old {
                continue;
            }
            for p in paths {
                let bytes = size_of(&p);
                let removed = if p.is_dir() {
                    fs::remove_dir_all(&p)
                } else {
                    fs::remove_file(&p)
                };
                if removed.is_ok() {
                    report.entries += 1;
                    report.bytes += bytes;
                }
            }
        }
    }
}

/// Sweeps one build directory (`target/debug`, `target/release`, …). The
/// caller holds its locks.
pub(crate) fn sweep_profile(profile_dir: &Path, max_age: Duration, now: SystemTime) -> Report {
    let mut report = Report::default();
    for sub in SUBDIRS {
        let split = if sub == "incremental" {
            split_incremental
        } else {
            split_hash
        };
        sweep_dir(&profile_dir.join(sub), split, max_age, now, &mut report);
    }
    report
}

/// Build directories under a target root: every directory with a Cargo
/// lock file, up to three levels deep (`target/<triple>/<profile>`,
/// `target/fluent/debug`).
pub(crate) fn profile_dirs(root: &Path) -> Vec<PathBuf> {
    fn walk(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
        if LOCKS.iter().any(|l| dir.join(l).is_file()) {
            out.push(dir.to_path_buf());
            return;
        }
        if depth == 0 {
            return;
        }
        if let Ok(entries) = fs::read_dir(dir) {
            for e in entries.flatten() {
                if e.file_type().is_ok_and(|t| t.is_dir()) {
                    walk(&e.path(), depth - 1, out);
                }
            }
        }
    }
    let mut out = Vec::new();
    walk(root, 3, &mut out);
    out
}

/// Sweeps every build directory under `root`, each while holding Cargo's
/// locks for it (waits while a build runs there).
pub(crate) fn sweep_locked(root: &Path, max_age: Duration) -> io::Result<Report> {
    let mut total = Report::default();
    for dir in profile_dirs(root) {
        let mut held = Vec::new();
        for name in LOCKS {
            let path = dir.join(name);
            if path.is_file() {
                let f = File::options().read(true).write(true).open(&path)?;
                f.lock()?;
                held.push(f);
            }
        }
        let r = sweep_profile(&dir, max_age, SystemTime::now());
        total.entries += r.entries;
        total.bytes += r.bytes;
        drop(held);
    }
    Ok(total)
}

/// The target root of a build script's `OUT_DIR` (the directory with
/// Cargo's `CACHEDIR.TAG`).
pub(crate) fn target_root(out_dir: &Path) -> Option<PathBuf> {
    out_dir
        .ancestors()
        .find(|p| p.join("CACHEDIR.TAG").is_file())
        .map(Path::to_path_buf)
}

/// From a build script: once a day, start the sweeper as a detached copy
/// of this build script (it waits for the running build, then sweeps).
/// Not on CI, not with `CLIPFORGE_NO_SWEEP`, and only on Unix, where a
/// running executable can be replaced by the next build.
pub(crate) fn maybe_spawn() {
    if !cfg!(unix) || std::env::var_os("CI").is_some() || std::env::var_os(NO_SWEEP_ENV).is_some() {
        return;
    }
    let Some(root) = std::env::var_os("OUT_DIR").and_then(|d| target_root(Path::new(&d))) else {
        return;
    };
    let stamp = root.join(STAMP);
    let due = fs::metadata(&stamp)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| SystemTime::now().duration_since(t).ok())
        .is_none_or(|age| age >= EVERY);
    if !due || fs::write(&stamp, b"").is_err() {
        return;
    }
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let _ = std::process::Command::new(exe)
        .env(SWEEP_ENV, &root)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn();
}

/// The sweeper side of [`maybe_spawn`]: returns true if this process was
/// started as the sweeper (and has swept).
pub(crate) fn run_if_sweeper() -> bool {
    let Some(root) = std::env::var_os(SWEEP_ENV) else {
        return false;
    };
    let _ = sweep_locked(Path::new(&root), MAX_AGE);
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAY: Duration = Duration::from_secs(24 * 3600);

    fn touch(path: &Path, age: Duration, now: SystemTime) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(path, b"12345").unwrap();
        let f = File::options().write(true).open(path).unwrap();
        f.set_modified(now - age).unwrap();
    }

    #[test]
    fn artifact_names_split_into_name_and_hash() {
        assert_eq!(
            split_hash("libfoo_bar-0123456789abcdef.rlib"),
            Some(("libfoo_bar", "0123456789abcdef"))
        );
        assert_eq!(
            split_hash("clipforge-app-0123456789abcdef"),
            Some(("clipforge-app", "0123456789abcdef"))
        );
        assert_eq!(
            split_hash("core-0123456789abcdef.0abc.rcgu.o"),
            Some(("core", "0123456789abcdef"))
        );
        assert_eq!(split_hash("clipforge"), None);
        assert_eq!(
            split_incremental("ui-2oeaf76xllvfr"),
            Some(("ui", "2oeaf76xllvfr"))
        );
        assert_eq!(split_incremental("notes"), None);
        assert_eq!(split_hash("foo-0123456789abcdefgh"), None);
    }

    #[test]
    fn superseded_old_builds_go_the_newest_and_recent_ones_stay() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("debug");
        let now = SystemTime::now();
        let deps = p.join("deps");
        // syn: an old superseded build, a recent second variant, the newest.
        touch(&deps.join("libsyn-aaaaaaaaaaaaaaaa.rlib"), 30 * DAY, now);
        touch(&deps.join("libsyn-aaaaaaaaaaaaaaaa.rmeta"), 30 * DAY, now);
        touch(&deps.join("libsyn-bbbbbbbbbbbbbbbb.rlib"), 2 * DAY, now);
        touch(&deps.join("libsyn-cccccccccccccccc.rlib"), DAY / 2, now);
        // Only build of a crate, however old: stays.
        touch(&deps.join("libonce-dddddddddddddddd.rlib"), 90 * DAY, now);
        // Incremental: an old configuration of the app and the current one.
        touch(
            &p.join("incremental/clipforge-28z2jrhzzrs9m/s-1/a.bin"),
            20 * DAY,
            now,
        );
        touch(
            &p.join("incremental/clipforge-18oygt1kh6lnb/s-2/b.bin"),
            DAY,
            now,
        );
        touch(&p.join("incremental/notes/readme.txt"), 20 * DAY, now);
        // Top-level binaries are not touched.
        touch(&p.join("clipforge"), 60 * DAY, now);

        let r = sweep_profile(&p, 7 * DAY, now);
        assert_eq!(r.entries, 3, "{r:?}");
        assert!(!deps.join("libsyn-aaaaaaaaaaaaaaaa.rlib").exists());
        assert!(!deps.join("libsyn-aaaaaaaaaaaaaaaa.rmeta").exists());
        assert!(deps.join("libsyn-bbbbbbbbbbbbbbbb.rlib").exists());
        assert!(deps.join("libsyn-cccccccccccccccc.rlib").exists());
        assert!(deps.join("libonce-dddddddddddddddd.rlib").exists());
        assert!(!p.join("incremental/clipforge-28z2jrhzzrs9m").exists());
        assert!(p.join("incremental/clipforge-18oygt1kh6lnb").exists());
        assert!(
            p.join("incremental/notes").exists(),
            "not a cache dir: left alone"
        );
        assert!(p.join("clipforge").exists());
    }

    #[test]
    fn build_dirs_are_found_by_their_lock_files_and_swept_under_lock() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::write(root.join("CACHEDIR.TAG"), b"").unwrap();
        for d in [
            "debug",
            "release",
            "fluent/debug",
            "x86_64-pc-windows-msvc/debug",
        ] {
            fs::create_dir_all(root.join(d)).unwrap();
            fs::write(root.join(d).join(".cargo-lock"), b"").unwrap();
        }
        fs::create_dir_all(root.join("screenshots")).unwrap();
        let mut found = profile_dirs(root);
        found.sort();
        assert_eq!(found.len(), 4, "{found:?}");
        let now = SystemTime::now();
        touch(
            &root.join("release/deps/libx-aaaaaaaaaaaaaaaa.rlib"),
            30 * DAY,
            now,
        );
        touch(
            &root.join("release/deps/libx-bbbbbbbbbbbbbbbb.rlib"),
            Duration::ZERO,
            now,
        );
        let r = sweep_locked(root, 7 * DAY).unwrap();
        assert_eq!(r.entries, 1);
        assert_eq!(r.bytes, 5);
        assert_eq!(
            target_root(&root.join("debug/build/app-0123456789abcdef/out")),
            Some(root.to_path_buf())
        );
    }
}
