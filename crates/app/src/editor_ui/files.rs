//! Project files: the managed projects folder, autosave, open / save /
//! close, and the project settings window. Part of `editor_ui`;
//! works on the same `Inner` state.

use std::path::PathBuf;
use std::time::Instant;

use clipforge_core::{Aspect, Project, Ticks};
use clipforge_library::Library;
use slint::ComponentHandle;
use tracing::{info, warn};

use super::Inner;
use crate::editor_view::{self, media_ref_for};
use crate::session;
use crate::ui::EditorState;

impl Inner {
    /// Title, event date and orientation into the project settings window.
    pub(super) fn sync_project_settings(&self) {
        let Some(pw) = &self.project_window else {
            return;
        };
        pw.set_project_name(self.project.name.clone().into());
        let event = self
            .project
            .event_date_ms
            .or_else(|| self.project.earliest_capture_ms());
        pw.set_event_suggested(self.project.event_date_ms.is_none());
        pw.set_event_text(
            event
                .map(crate::format::date_utc)
                .unwrap_or_default()
                .into(),
        );
        let (y, m, d, _, _) = crate::format::civil_utc(event.unwrap_or_else(session::now_ms));
        pw.set_event_date(crate::ui::Date {
            year: i32::try_from(y).unwrap_or(2026),
            month: i32::try_from(m).unwrap_or(1),
            day: i32::try_from(d).unwrap_or(1),
        });
        let dated = |ms: i64| {
            if ms > 0 {
                crate::format::date_utc(ms)
            } else {
                String::new()
            }
        };
        pw.set_created_text(dated(self.project.created_at_ms).into());
        pw.set_edited_text(dated(self.project.modified_at_ms).into());
        pw.set_aspect_index(i32::from(
            self.project.settings.aspect == Aspect::Portrait9x16,
        ));
    }

    /// App menu "Project settings…": shows the window above the main one.
    pub(super) fn open_project_settings(&self) {
        self.sync_project_settings();
        let (Some(pw), Some(main)) = (&self.project_window, self.state()) else {
            return;
        };
        if let Err(e) = pw.show() {
            warn!(error = %e, "cannot show the project settings window");
        }
        crate::window_chrome::dark_title_bar(pw.window());
        crate::window_chrome::keep_above_main(pw.window(), main.window());
    }

    pub(super) fn release_project_settings(&self) {
        if let (Some(pw), Some(main)) = (&self.project_window, self.state()) {
            crate::window_chrome::release_from_main(pw.window(), main.window());
        }
    }

    pub(super) fn close_project_settings(&mut self) {
        self.release_project_settings();
        if let Some(pw) = &self.project_window {
            let _ = pw.hide();
        }
    }

    pub(super) fn autosave_path(&self) -> PathBuf {
        self.dirs.data.join(session::SESSION_FILE)
    }

    /// Writes the project into its file in the projects folder; a new
    /// project gets a file once it has content.
    pub(super) fn save_managed(&mut self) {
        if self.project_path.is_none() && crate::projects::is_empty(&self.project) {
            return;
        }
        let path = match &self.project_path {
            Some(p) if self.store.is_managed(p) => p.clone(),
            _ => self.store.new_path(),
        };
        match self.store.save(&path, &mut self.project, session::now_ms()) {
            Ok(()) => {
                self.project_path = Some(path);
                self.history.mark_saved();
            }
            Err(e) => {
                warn!(error = %e, "save failed");
                if let Some(w) = self.state() {
                    w.global::<EditorState>().set_status_text(e.into());
                }
            }
        }
    }

    pub(super) fn autosave(&mut self) {
        self.save_managed();
        self.dirty_since = None;
        let session = session::Session::new(
            &self.project,
            self.project_path.as_deref(),
            self.history.is_dirty(),
            session::now_ms(),
        );
        match session
            .as_ref()
            .and_then(session::Session::encode)
            .ok_or("cannot encode the session")
        {
            Ok(json) => {
                let path = self.autosave_path();
                let tmp = path.with_extension("tmp");
                if std::fs::write(&tmp, json)
                    .and_then(|()| std::fs::rename(&tmp, &path))
                    .is_err()
                {
                    warn!("autosave failed");
                }
            }
            Err(e) => warn!(error = %e, "autosave serialisation failed"),
        }
    }

    pub(super) fn new_project(&mut self) {
        self.save_managed();
        self.discard_project();
    }

    /// Starts an empty project without saving the open one (its file was
    /// just deleted in the browser: saving would bring it back).
    pub(super) fn discard_project(&mut self) {
        self.project = Project::new();
        self.reset_preview();
        self.history.clear();
        self.selection.clear();
        self.project_path = None;
        self.playhead = Ticks::ZERO;
        self.playing = false;
        self.preview_dirty = true;
        self.dirty_since = Some(Instant::now());
        self.sync_all();
    }

    /// File > Open…: the project browser.
    pub(super) fn open_project(&self) {
        if let Some(show) = self.show_browser.clone() {
            show();
        }
    }

    /// File > Close project: save, start empty, show the browser.
    pub(super) fn close_project(&mut self) {
        self.new_project();
        self.project_path = None;
        self.autosave();
        self.open_project();
    }

    pub(super) fn open_project_path(&mut self, path: PathBuf) {
        if self.project_path.as_deref() == Some(path.as_path()) {
            return;
        }
        self.save_managed();
        // A file from elsewhere is copied into the projects folder.
        let path = if self.store.is_managed(&path) {
            path
        } else {
            match self.store.import(&path, session::now_ms()) {
                Ok(p) => p,
                Err(e) => {
                    warn!(error = %e, "open failed");
                    if let Some(w) = self.state() {
                        w.global::<EditorState>().set_status_text(e.into());
                    }
                    return;
                }
            }
        };
        match std::fs::read_to_string(&path)
            .map_err(|e| e.to_string())
            .and_then(|t| Project::from_json(&t).map_err(|e| e.to_string()))
        {
            Ok(mut p) => {
                adopt_fixes(&mut p, &self.library);
                self.project = p;
                self.reset_preview();
                self.history.clear();
                self.selection.clear();
                self.project_path = Some(path);
                self.playhead = Ticks::ZERO;
                self.preview_dirty = true;
                self.dirty_since = Some(Instant::now());
                self.sync_all();
            }
            Err(e) => {
                warn!(error = %e, "open failed");
                if let Some(w) = self.state() {
                    w.global::<EditorState>().set_status_text(e.into());
                }
            }
        }
    }

    /// Cmd/Ctrl+S saves at once.
    pub(super) fn save_project(&mut self) {
        self.save_managed();
        self.sync_project();
    }

    /// The suggested file name of "Save a copy…".
    pub(super) fn copy_file_name(&self) -> String {
        let name = if self.project.name.is_empty() {
            "slideshow"
        } else {
            self.project.name.as_str()
        };
        format!("{name}.clipforge.json")
    }

    /// "Save a copy…" writes the project to `path` anywhere (the open
    /// project stays in the projects folder). The caller picked the path with
    /// no borrow held.
    pub(super) fn write_copy(&mut self, path: &std::path::Path) -> bool {
        match self
            .project
            .to_json()
            .map_err(|e| e.to_string())
            .and_then(|j| std::fs::write(path, j).map_err(|e| e.to_string()))
        {
            Ok(()) => true,
            Err(e) => {
                warn!(error = %e, "save failed");
                if let Some(w) = self.state() {
                    w.global::<EditorState>().set_status_text(e.into());
                }
                false
            }
        }
    }
}

/// A loaded project takes the library's current fixes (capture date,
/// rotation, crop area) of its media.
pub(super) fn adopt_fixes(project: &mut Project, library: &Library) {
    let cat = library.catalogue();
    let mut n = editor_view::adopt_library_fixes(project, |id| {
        cat.get(id).ok().as_ref().and_then(media_ref_for)
    });
    // A record that gives no whole reference (not probed, unreadable) still
    // gives the file's current path (#43), as it does while the project is open.
    for r in project.media.values_mut() {
        if let Ok(rec) = cat.get(r.id)
            && media_ref_for(&rec).is_none()
            && rec.path != r.path
        {
            r.path = rec.path;
            n += 1;
        }
    }
    if n > 0 {
        info!(n, "project follows library fixes made while it was closed");
    }
}
