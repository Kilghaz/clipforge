//! About information: where the packaged app keeps the third-party
//! licence report (`cargo about`, bundled by the packager).

use std::path::{Path, PathBuf};

pub(crate) const LICENCES_FILE: &str = "THIRD_PARTY_LICENSES.html";

/// The licence report next to the executable (Windows installer), in the
/// bundle's Resources (macOS app), or in `target/` for development builds.
#[must_use]
pub(crate) fn licences_path(exe: &Path) -> Option<PathBuf> {
    let dir = exe.parent()?;
    let mut candidates = vec![
        dir.join(LICENCES_FILE),
        dir.join("../Resources").join(LICENCES_FILE),
    ];
    // target/debug/clipforge → target/THIRD_PARTY_LICENSES.html
    if let Some(target) = dir.parent() {
        candidates.push(target.join(LICENCES_FILE));
    }
    candidates.into_iter().find(|p| p.is_file())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_report_is_found_where_each_package_puts_it() {
        let dir = tempfile::tempdir().unwrap();
        // Windows: next to the exe.
        let win = dir.path().join("win");
        std::fs::create_dir_all(&win).unwrap();
        std::fs::write(win.join(LICENCES_FILE), "x").unwrap();
        assert_eq!(
            licences_path(&win.join("clipforge.exe")),
            Some(win.join(LICENCES_FILE))
        );
        // macOS: Contents/MacOS/clipforge → Contents/Resources.
        let contents = dir.path().join("ClipForge.app/Contents");
        std::fs::create_dir_all(contents.join("MacOS")).unwrap();
        std::fs::create_dir_all(contents.join("Resources")).unwrap();
        std::fs::write(contents.join("Resources").join(LICENCES_FILE), "x").unwrap();
        let found = licences_path(&contents.join("MacOS/clipforge")).unwrap();
        assert!(found.ends_with(Path::new("Resources").join(LICENCES_FILE)));
        // Nothing there.
        let empty = dir.path().join("empty/bin");
        std::fs::create_dir_all(&empty).unwrap();
        assert_eq!(licences_path(&empty.join("clipforge")), None);
    }
}
