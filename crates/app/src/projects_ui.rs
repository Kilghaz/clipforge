//! Glue between the project browser window and the projects folder
//! (docs/ux/decisions/project-browser.md). Runs on the UI thread.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use clipforge_jobs::Priority;
use clipforge_library::{Library, ThumbLevel};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};
use tracing::warn;

use crate::editor_ui::ProjectHandles;
use crate::format;
use crate::projects::{Entry, ProjectStore, SortBy, filter_sort};
use crate::ui::{MainWindow, ProjectCard, ProjectsWindow, Strings};

pub(crate) struct ProjectsController {
    inner: Rc<RefCell<Inner>>,
}

struct Inner {
    window: ProjectsWindow,
    main: slint::Weak<MainWindow>,
    store: Rc<ProjectStore>,
    library: Arc<Library>,
    editor: ProjectHandles,
    /// What the window shows, in order.
    shown: Vec<Entry>,
    all: Vec<Entry>,
    search: String,
    sort: SortBy,
}

impl ProjectsController {
    pub(crate) fn new(
        main: &MainWindow,
        store: Rc<ProjectStore>,
        library: Arc<Library>,
        editor: ProjectHandles,
    ) -> Option<Self> {
        let window = ProjectsWindow::new()
            .inspect_err(|e| warn!(error = %e, "cannot create the projects window"))
            .ok()?;
        window
            .global::<crate::ui::Shell>()
            .set_macos(cfg!(target_os = "macos"));
        let inner = Rc::new(RefCell::new(Inner {
            window: window.clone_strong(),
            main: main.as_weak(),
            store,
            library,
            editor,
            shown: Vec::new(),
            all: Vec::new(),
            search: String::new(),
            sort: SortBy::Modified,
        }));
        macro_rules! on {
            ($setter:ident, |$i:ident $(, $arg:ident)*| $body:expr) => {{
                let inner = Rc::clone(&inner);
                window.$setter(move |$($arg),*| {
                    #[allow(unused_mut)]
                    let mut $i = inner.borrow_mut();
                    $body
                });
            }};
        }
        on!(on_search_changed, |i, t| {
            i.search = t.to_string();
            i.show_list();
        });
        on!(on_sort_changed, |i, idx| {
            i.sort = SortBy::from_index(idx);
            i.show_list();
        });
        on!(on_close_window, |i| i.hide());
        {
            let inner = Rc::clone(&inner);
            window.window().on_close_requested(move || {
                if let Ok(i) = inner.try_borrow() {
                    i.release();
                }
                slint::CloseRequestResponse::HideWindow
            });
        }
        // Editor calls below may call back into the browser; release the
        // borrow first.
        {
            let inner = Rc::clone(&inner);
            window.on_open(move |idx| {
                let (path, open) = {
                    let i = inner.borrow();
                    (i.path_at(idx), Rc::clone(&i.editor.open))
                };
                if let Some(path) = path {
                    open(path);
                    inner.borrow().hide();
                }
            });
        }
        {
            let inner = Rc::clone(&inner);
            window.on_new_project(move || {
                let new = Rc::clone(&inner.borrow().editor.new);
                new();
                inner.borrow().hide();
            });
        }
        {
            let inner = Rc::clone(&inner);
            window.on_open_file(move || {
                // Pick without holding the borrow: the dialog runs a modal loop.
                let window = inner.borrow().window.clone_strong();
                let dialog = crate::dialog_parent::parented(
                    rfd::FileDialog::new().add_filter("ClipForge project", &["json"]),
                    window.window(),
                );
                let Some(file) = dialog.pick_file() else {
                    return;
                };
                let open = Rc::clone(&inner.borrow().editor.open);
                open(file);
                inner.borrow().hide();
            });
        }
        {
            let inner = Rc::clone(&inner);
            window.on_rename(move |idx, title| {
                let (path, current, retitle) = {
                    let i = inner.borrow();
                    let path = i.path_at(idx);
                    let current = path.as_ref().is_some_and(|p| i.is_current(p));
                    (path, current, Rc::clone(&i.editor.retitle))
                };
                let Some(path) = path else { return };
                if current {
                    // The editor holds the open project: rename it there.
                    retitle(title.trim().to_owned());
                } else if let Err(e) =
                    inner
                        .borrow()
                        .store
                        .rename(&path, &title, clipforge_library::now_ms())
                {
                    warn!(error = %e, "rename failed");
                }
                inner.borrow_mut().refresh();
            });
        }
        on!(on_duplicate, |i, idx| {
            if let (Some(path), Some(main)) = (i.path_at(idx), i.main.upgrade()) {
                let strings = main.global::<Strings>();
                strings.set_name(SharedString::from(i.title_at(idx)));
                let title = strings.get_copy_title().to_string();
                if let Err(e) = i
                    .store
                    .duplicate(&path, &title, clipforge_library::now_ms())
                {
                    warn!(error = %e, "duplicate failed");
                }
            }
            i.refresh();
        });
        on!(on_reveal, |i, idx| {
            if let Some(path) = i.path_at(idx)
                && let Err(e) = clipforge_platform::reveal_in_file_manager(&path)
            {
                warn!(error = %e, "reveal failed");
            }
        });
        {
            let inner = Rc::clone(&inner);
            window.on_delete(move |idx| {
                let (path, deleted) = {
                    let i = inner.borrow();
                    (i.path_at(idx), Rc::clone(&i.editor.deleted))
                };
                let Some(path) = path else { return };
                // The editor lets go of it first (it would save it again).
                deleted(path.clone());
                let i = inner.borrow();
                if let Err(e) = i.store.delete(&path) {
                    warn!(error = %e, "delete failed");
                }
                drop(i);
                inner.borrow_mut().refresh();
            });
        }
        Some(ProjectsController { inner })
    }

    /// A closure that shows the browser (for the editor's File > Open).
    pub(crate) fn show_handle(&self) -> Rc<dyn Fn()> {
        let inner = Rc::clone(&self.inner);
        Rc::new(move || {
            // Called from inside an editor borrow: defer the refresh, which
            // asks the editor for its current project.
            let inner = Rc::clone(&inner);
            slint::Timer::single_shot(std::time::Duration::ZERO, move || {
                crate::reentry::run_or_defer(&inner, Inner::show);
            });
        })
    }
}

impl Inner {
    fn show(&mut self) {
        (self.editor.flush)();
        self.refresh();
        self.window.set_selected(-1);
        self.window.set_renaming(-1);
        self.window.set_confirm_delete(-1);
        if let Err(e) = self.window.show() {
            warn!(error = %e, "cannot show the projects window");
        }
        crate::window_chrome::dark_title_bar(self.window.window());
        // Above the main window, not above other apps.
        if let Some(main) = self.main.upgrade() {
            crate::window_chrome::keep_above_main(self.window.window(), main.window());
        }
    }

    fn release(&self) {
        if let Some(main) = self.main.upgrade() {
            crate::window_chrome::release_from_main(self.window.window(), main.window());
        }
    }

    fn hide(&self) {
        self.release();
        let _ = self.window.hide();
    }

    fn path_at(&self, idx: i32) -> Option<PathBuf> {
        usize::try_from(idx)
            .ok()
            .and_then(|i| self.shown.get(i))
            .map(|e| e.path.clone())
    }

    fn title_at(&self, idx: i32) -> String {
        usize::try_from(idx)
            .ok()
            .and_then(|i| self.shown.get(i))
            .map(|e| e.summary.title.clone())
            .unwrap_or_default()
    }

    fn is_current(&self, path: &PathBuf) -> bool {
        (self.editor.current)().as_ref() == Some(path)
    }

    /// Reads the folder again (after saving the open project).
    fn refresh(&mut self) {
        let current = (self.editor.current)();
        self.all = self.store.list();
        self.window.set_none_saved(self.all.is_empty());
        self.show_list_with(current.as_ref());
    }

    fn show_list(&mut self) {
        let current = (self.editor.current)();
        self.show_list_with(current.as_ref());
    }

    fn show_list_with(&mut self, current: Option<&PathBuf>) {
        self.shown = filter_sort(&self.all, &self.search, self.sort);
        let cards: Vec<ProjectCard> = self
            .shown
            .iter()
            .map(|e| {
                let s = &e.summary;
                let cover = s.cover.and_then(|id| {
                    self.library
                        .request_thumb(id, ThumbLevel::Medium, Priority::Interactive)
                        .and_then(|p| slint::Image::load_from_path(&p).ok())
                });
                ProjectCard {
                    title: s.title.clone().into(),
                    event: s
                        .event_date_ms
                        .map(format::date_utc)
                        .unwrap_or_default()
                        .into(),
                    clips: i32::try_from(s.clips).unwrap_or(i32::MAX),
                    length: format::duration(clipforge_core::Ticks::from_millis(s.length_ms))
                        .into(),
                    edited: format::date_utc(s.modified_at_ms).into(),
                    has_cover: cover.is_some(),
                    cover: cover.unwrap_or_default(),
                    current: current == Some(&e.path),
                }
            })
            .collect();
        self.window.set_cards(ModelRc::new(VecModel::from(cards)));
    }
}
