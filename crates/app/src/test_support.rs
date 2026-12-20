//! Shared fixtures for in-crate tests that need a real window, library and
//! controllers (testing backend, temporary data folder, manual scheduler).
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stderr
)]

use std::path::PathBuf;
use std::sync::Arc;

use clipforge_core::MediaId;
use clipforge_jobs::Scheduler;
use clipforge_library::{FolderId, Library};
use clipforge_media::Backends;
use clipforge_platform::AppDirs;

use crate::ui::MainWindow;

pub(crate) struct TestEnv {
    pub(crate) window: MainWindow,
    pub(crate) library: Arc<Library>,
    /// `Scheduler::new(0)`: nothing runs until `run_jobs`.
    pub(crate) scheduler: Arc<Scheduler>,
    pub(crate) backends: Backends,
    pub(crate) dirs: AppDirs,
    _tmp: tempfile::TempDir,
}

pub(crate) fn env() -> TestEnv {
    env_with(Backends::new(None))
}

/// [`env`] whose library reads media with ffmpeg (videos, audio); `None`
/// when ffmpeg is not installed.
pub(crate) fn env_with_ffmpeg() -> Option<TestEnv> {
    let backends = Backends::discover();
    if !backends.has_ffmpeg() {
        eprintln!("ffmpeg not installed; skipping");
        return None;
    }
    Some(env_with(backends))
}

fn env_with(backends: Backends) -> TestEnv {
    i_slint_backend_testing::init_no_event_loop();
    let window = MainWindow::new().unwrap();
    let _ = slint::select_bundled_translation("en");
    let tmp = tempfile::tempdir().unwrap();
    let dirs = AppDirs {
        config: tmp.path().join("config"),
        data: tmp.path().join("data"),
        cache: tmp.path().join("cache"),
    };
    for d in [&dirs.config, &dirs.data, &dirs.cache] {
        std::fs::create_dir_all(d).unwrap();
    }
    let scheduler = Arc::new(Scheduler::new(0));
    let library = Arc::new(Library::open(&dirs, backends.clone(), Arc::clone(&scheduler)).unwrap());
    TestEnv {
        window,
        library,
        scheduler,
        backends,
        dirs,
        _tmp: tmp,
    }
}

pub(crate) fn fixture(name: &str) -> PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures")
        .join(name)
}

impl TestEnv {
    pub(crate) fn editor(&self) -> crate::editor_ui::EditorController {
        crate::editor_ui::EditorController::new(
            &self.window,
            Arc::clone(&self.library),
            Arc::clone(&self.scheduler),
            self.backends.clone(),
            self.dirs.clone(),
            false,
        )
    }

    pub(crate) fn library_controller(&self) -> crate::library_ui::LibraryController {
        let c = crate::library_ui::LibraryController::new(&self.window, Arc::clone(&self.library));
        c.connect_retouch(self.backends.clone(), &self.dirs.data);
        c
    }

    /// Imports fixtures into `folder` (None = top level), runs every job;
    /// returns the new ids in the order of `names`.
    pub(crate) fn import(&self, names: &[&str], folder: Option<FolderId>) -> Vec<MediaId> {
        let media = self._tmp.path().join("media");
        std::fs::create_dir_all(&media).unwrap();
        let paths: Vec<PathBuf> = names
            .iter()
            .map(|n| {
                let to = media.join(n);
                std::fs::copy(fixture(n), &to).unwrap();
                to
            })
            .collect();
        let _job = self.library.import_into(paths.clone(), folder);
        self.run_jobs();
        paths
            .iter()
            .map(|p| {
                self.library
                    .catalogue()
                    .find_by_path(p)
                    .unwrap()
                    .unwrap_or_else(|| panic!("{} was not imported", p.display()))
                    .id
            })
            .collect()
    }

    /// Runs queued jobs until the queue is empty.
    pub(crate) fn run_jobs(&self) {
        while self.scheduler.run_one() {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn env_imports_fixtures_into_a_folder() {
        let e = env();
        let folder = e
            .library
            .catalogue()
            .create_folder(None, "Trip", clipforge_library::now_ms())
            .unwrap();
        let ids = e.import(
            &["photo_landscape.jpg", "photo_portrait.png"],
            Some(folder.id),
        );
        assert_eq!(ids.len(), 2);
        assert_ne!(ids[0], ids[1]);
        for id in ids {
            let r = e.library.catalogue().get(id).unwrap();
            assert_eq!(r.organise.folder, Some(folder.id));
        }
    }

    #[test]
    fn env_builds_both_controllers() {
        let e = env();
        let _editor = e.editor();
        let _library = e.library_controller();
    }
}
