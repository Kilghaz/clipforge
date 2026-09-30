//! Glue between the Slint `LibraryState` global and `clipforge_library`.
//!
//! Everything here runs on the UI thread. Background work happens inside
//! the library; results arrive as events that a timer drains.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use clipforge_core::MediaId;
use clipforge_jobs::Priority;
use clipforge_library::{
    Folder, FolderId, FolderScope, Library, LibraryEvent, MediaRecord, ProbeState, Query, Tag,
    TagId, ThumbLevel,
};
use clipforge_media::MediaKind;
use slint::{ComponentHandle, Model, ModelRc, SharedString, Timer, TimerMode, VecModel};
use tracing::{debug, warn};

use crate::format;
use crate::library_view::{
    self, GridNav, GridSelection, KeyMode, ThumbWindow, ViewState, columns_for_width, grid_nav,
    row_count, row_of,
};
use crate::reentry::run_or_defer;
use crate::ui::{
    Crumb, FolderCell, FolderChoice, GridRow, InspectorInfo, LibraryState, MainWindow, MediaCell,
    Shell, TagChip, TagView,
};

/// How many cells keep a decoded thumbnail in memory.
const THUMB_WINDOW: usize = 800;
/// Minimum interval between grid rebuilds while events stream in.
const REFRESH_INTERVAL: Duration = Duration::from_millis(150);

mod focus;

pub(crate) struct LibraryController {
    inner: Rc<RefCell<Inner>>,
    _timer: Timer,
}

struct Inner {
    library: Arc<Library>,
    window: slint::Weak<MainWindow>,
    view: ViewState,
    ids: Vec<MediaId>,
    index_of: HashMap<MediaId, usize>,
    columns: usize,
    rows: Rc<VecModel<GridRow>>,
    row_models: Vec<Rc<VecModel<MediaCell>>>,
    thumbs: ThumbWindow,
    /// Decoded small thumbnails for cells inside the thumb window.
    images: HashMap<MediaId, slint::Image>,
    selection: GridSelection,
    /// Cell that currently carries `focused` in the model.
    shown_focus: Option<usize>,
    dirty: bool,
    last_refresh: Instant,
    /// Editor hook: add these library items to the timeline.
    add_to_timeline: Option<Rc<dyn Fn(Vec<MediaId>)>>,
    /// Editor hook: a preview-size thumbnail is ready.
    preview_ready: Option<Rc<dyn Fn(MediaId, PathBuf)>>,
    /// Editor hook: drag hover over the strip (`Some(x)` in strip content px) or leave.
    drop_hover: Option<Rc<dyn Fn(Option<f32>)>>,
    /// Editor hook: drop these items at strip content x.
    drop_insert: Option<DropInsertHook>,
    /// Press-and-drag state.
    press: Option<Press>,
    marquee: Option<Marquee>,
    /// The running cloud download, for Cancel.
    download: Option<clipforge_jobs::CancellationToken>,
    /// Items the open project uses (badge, "Unused only").
    used: HashSet<MediaId>,
    folders: Vec<Folder>,
    tags: Vec<(Tag, u64)>,
    /// Leading rows of the grid that hold folder tiles.
    folder_rows: usize,
    list_mode: bool,
    width: f32,
    /// Editor hook: the library fixed these items (date, rotation).
    media_fixed: Option<Rc<dyn Fn(Vec<clipforge_core::MediaRef>)>>,
    /// Editor hook: "Add as collage".
    add_collage: Option<Rc<dyn Fn(Vec<MediaId>)>>,
    /// Editor hook: into the selected collage (at a point of its canvas).
    add_to_collage: Option<CollageDropHook>,
    /// Editor hook: a library drag is over the collage canvas.
    collage_hover: Option<Rc<dyn Fn(bool)>>,
    /// The focus point window is open for this photo.
    focus_edit: Option<focus::FocusEdit>,
    /// The focus point window (created hidden at start).
    focus_window: Option<crate::ui::FocusWindow>,
}

/// Rubber-band selection in progress.
#[derive(Clone)]
struct Marquee {
    /// Start point in grid coordinates.
    start: (f32, f32),
    /// Selection when the marquee began (kept when additive).
    base: std::collections::HashSet<MediaId>,
    additive: bool,
}

/// Callback that adds library items to the selected collage, before the
/// cell at a canvas point (fractions) or at the end.
pub(crate) type CollageDropHook = Rc<dyn Fn(Vec<MediaId>, Option<(f32, f32)>)>;

/// Callback that inserts library items into the timeline at a strip x.
type DropInsertHook = Rc<dyn Fn(Vec<MediaId>, f32)>;

struct Press {
    index: usize,
    start: Option<(f32, f32)>,
    dragging: bool,
    /// Whether the press should turn into a plain select on release.
    select_on_release: bool,
}

impl LibraryController {
    pub(crate) fn new(window: &MainWindow, library: Arc<Library>) -> Self {
        let rows = Rc::new(VecModel::default());
        let inner = Rc::new(RefCell::new(Inner {
            library,
            window: window.as_weak(),
            view: ViewState::default(),
            ids: Vec::new(),
            index_of: HashMap::new(),
            columns: 1,
            rows: Rc::clone(&rows),
            row_models: Vec::new(),
            thumbs: ThumbWindow::new(THUMB_WINDOW),
            images: HashMap::new(),
            selection: GridSelection::default(),
            shown_focus: None,
            dirty: true,
            last_refresh: Instant::now() - REFRESH_INTERVAL,
            add_to_timeline: None,
            download: None,
            preview_ready: None,
            drop_hover: None,
            drop_insert: None,
            press: None,
            marquee: None,
            used: HashSet::new(),
            folders: Vec::new(),
            tags: Vec::new(),
            folder_rows: 0,
            list_mode: false,
            width: 0.0,
            media_fixed: None,
            add_collage: None,
            add_to_collage: None,
            collage_hover: None,
            focus_edit: None,
            focus_window: None,
        }));
        let focus_window = focus::create_window(&inner);
        inner.borrow_mut().focus_window = focus_window;
        let state = window.global::<LibraryState>();
        state.set_rows(ModelRc::from(rows));

        macro_rules! on {
            ($setter:ident, |$i:ident $(, $arg:ident)*| $body:expr) => {{
                let inner = Rc::clone(&inner);
                state.$setter(move |$($arg),*| {
                    #[allow(unused_mut)]
                    let mut $i = inner.borrow_mut();
                    $body
                });
            }};
        }
        // File dialogs run a native modal loop: pick first, without holding
        // the controller, then import.
        {
            let inner = Rc::clone(&inner);
            state.on_add_files(move || {
                let exts: Vec<&str> = MediaKind::supported_extensions().collect();
                let picked = rfd::FileDialog::new()
                    .add_filter("Media", &exts)
                    .pick_files()
                    .unwrap_or_default();
                inner.borrow().start_import(picked);
            });
        }
        {
            let inner = Rc::clone(&inner);
            state.on_add_folder(move || {
                let picked = rfd::FileDialog::new().pick_folders().unwrap_or_default();
                inner.borrow().start_import(picked);
            });
        }
        on!(on_search_changed, |i, text| {
            i.view.search = text.to_string();
            i.mark_dirty();
        });
        on!(on_filter_changed, |i, idx| {
            i.view.filter = library_view::KindFilter::from_index(idx);
            i.mark_dirty();
        });
        on!(on_sort_changed, |i, idx| {
            let sort = library_view::SortChoice::from_index(idx);
            i.view.sort = sort;
            i.view.descending = sort.default_descending();
            i.sync_toolbar();
            i.mark_dirty();
        });
        on!(on_direction_toggled, |i| {
            i.view.descending = !i.view.descending;
            i.sync_toolbar();
            i.mark_dirty();
        });
        on!(on_cell_pressed, |i, idx, shift, toggle| {
            if let Ok(idx) = usize::try_from(idx) {
                i.cell_pressed(idx, shift, toggle);
            }
        });
        on!(on_cell_drag_moved, |i, idx, x, y| {
            if let Ok(idx) = usize::try_from(idx) {
                i.cell_drag_moved(idx, x, y);
            }
        });
        on!(on_cell_released, |i, idx, x, y| {
            if let Ok(idx) = usize::try_from(idx) {
                i.cell_released(idx, x, y);
            }
        });
        on!(on_marquee_start, |i, x, y, additive| i
            .marquee_start(x, y, additive));
        on!(on_marquee_move, |i, x, y| i.marquee_move(x, y));
        on!(on_marquee_end, |i| i.marquee_end());
        on!(on_select_all, |i| i.select_all());
        on!(on_clear_selection, |i| i.clear_selection());
        on!(on_cancel_drag, |i| i.cancel_drag());
        on!(on_grid_navigate, |i, nav, mode, page_rows| i
            .grid_navigate(nav, mode, page_rows));
        on!(on_grid_toggle_focused, |i| i.grid_toggle_focused());
        on!(on_grid_activate, |i| i.grid_activate());
        on!(on_grid_focus_entered, |i| i.grid_focus_entered());
        on!(on_cell_shown, |i, idx| {
            if let Ok(idx) = usize::try_from(idx) {
                i.cell_shown(idx);
            }
        });
        on!(on_grid_width_changed, |i, width| i.set_width(width));
        on!(on_remove_selected, |i| i.remove_selected());
        on!(on_reveal_selected, |i| i.reveal_selected());
        on!(on_download_selected, |i| i.download_selected());
        on!(on_cancel_download, |i| i.cancel_download());
        on!(on_add_selected_to_timeline, |i| {
            let ids = i.selection.ordered(&i.ids);
            if let (false, Some(hook)) = (ids.is_empty(), i.add_to_timeline.clone()) {
                hook(ids);
            }
        });
        on!(on_add_selection_as_collage, |i| i
            .add_selection_as_collage());
        on!(on_add_selection_to_collage, |i| {
            let ids = i.selection.ordered(&i.ids);
            if let (false, Some(hook)) = (ids.is_empty(), i.add_to_collage.clone()) {
                hook(ids, None);
            }
        });
        on!(on_open_focus, |i| i.open_focus());
        on!(on_add_all_to_timeline, |i| {
            if let Some(hook) = i.add_to_timeline.clone() {
                hook(i.ids.clone());
            }
        });
        on!(on_open_folder, |i, id| i.open_folder(id));
        on!(on_new_folder, |i| i.new_folder());
        on!(on_rename_folder, |i, id, name| i.rename_folder(id, &name));
        on!(on_delete_folder, |i, id| i.delete_folder(id));
        on!(on_move_selection_to, |i, id| i.move_selection_to(id));
        on!(on_toggle_tag_filter, |i, id| {
            let tag = TagId(i64::from(id));
            if let Some(pos) = i.view.tags.iter().position(|t| *t == tag) {
                i.view.tags.remove(pos);
            } else {
                i.view.tags.push(tag);
            }
            i.refresh();
        });
        on!(on_clear_tag_filter, |i| {
            i.view.tags.clear();
            i.refresh();
        });
        on!(on_create_tag, |i, label, color| i.create_tag(&label, color));
        on!(on_update_tag, |i, id, label, color| {
            let color = u8::try_from(color).unwrap_or(0);
            let _ = i
                .library
                .catalogue()
                .update_tag(TagId(i64::from(id)), &label, color);
            i.refresh();
        });
        on!(on_delete_tag, |i, id| {
            let tag = TagId(i64::from(id));
            let _ = i.library.catalogue().delete_tag(tag);
            i.view.tags.retain(|t| *t != tag);
            i.refresh();
        });
        on!(on_toggle_tag_on_selection, |i, id| i
            .toggle_tag_on_selection(TagId(i64::from(id))));
        on!(on_unused_toggled, |i, on| {
            i.view.unused_only = on;
            i.refresh();
        });
        on!(on_list_mode_toggled, |i, on| i.set_list_mode(on));
        on!(on_header_sort, |i, idx| {
            let (sort, desc) = library_view::header_sort(
                i.view.sort,
                i.view.descending,
                library_view::SortChoice::from_index(idx),
            );
            i.view.sort = sort;
            i.view.descending = desc;
            i.sync_toolbar();
            i.refresh();
        });
        on!(on_cell_context, |i, idx| {
            if let Ok(idx) = usize::try_from(idx) {
                i.cell_context(idx);
            }
        });
        on!(on_rotate_selection, |i, turns| i.rotate_selection(turns));
        on!(on_set_captured, |i, y, m, d, h, min| {
            let ms = format::unix_ms_utc(
                i64::from(y),
                u32::try_from(m).unwrap_or(1),
                u32::try_from(d).unwrap_or(1),
                u32::try_from(h).unwrap_or(0),
                u32::try_from(min).unwrap_or(0),
            );
            i.set_captured(Some(ms));
        });
        on!(on_reset_captured, |i| i.set_captured(None));
        on!(on_cell_double_clicked, |i, idx| {
            if let (Ok(idx), Some(hook)) = (usize::try_from(idx), i.add_to_timeline.clone())
                && let Some(id) = i.ids.get(idx)
            {
                hook(vec![*id]);
            }
        });

        let timer = Timer::default();
        {
            let inner = Rc::clone(&inner);
            timer.start(TimerMode::Repeated, Duration::from_millis(40), move || {
                // Skip the tick when a native modal loop runs while the
                // library is busy further down the stack (see editor timer).
                let Ok(mut i) = inner.try_borrow_mut() else {
                    return;
                };
                i.poll_width();
                i.pump_events();
                if i.dirty && i.last_refresh.elapsed() >= REFRESH_INTERVAL {
                    i.refresh();
                }
            });
        }
        {
            let mut i = inner.borrow_mut();
            i.set_width(state.get_grid_width());
            i.refresh();
        }
        LibraryController {
            inner,
            _timer: timer,
        }
    }

    /// Starts an import of the given paths (used by menu actions and tests).
    pub(crate) fn import(&self, paths: Vec<PathBuf>) {
        self.inner.borrow().start_import(paths);
    }

    /// Connects the editor: adding items to the timeline, preview thumbs and
    /// drag-and-drop into the strip.
    pub(crate) fn connect_editor(
        &self,
        add: Rc<dyn Fn(Vec<MediaId>)>,
        preview_ready: Rc<dyn Fn(MediaId, PathBuf)>,
        drop_hover: Rc<dyn Fn(Option<f32>)>,
        drop_insert: DropInsertHook,
    ) {
        let mut i = self.inner.borrow_mut();
        i.add_to_timeline = Some(add);
        i.preview_ready = Some(preview_ready);
        i.drop_hover = Some(drop_hover);
        i.drop_insert = Some(drop_insert);
    }

    /// The library tells the editor about fixed items (capture date,
    /// rotation) so clips of the open project follow.
    pub(crate) fn connect_media_fixed(&self, hook: Rc<dyn Fn(Vec<clipforge_core::MediaRef>)>) {
        self.inner.borrow_mut().media_fixed = Some(hook);
    }

    /// "Add as collage" goes to the editor.
    pub(crate) fn connect_collage(
        &self,
        add_as: Rc<dyn Fn(Vec<MediaId>)>,
        add_to: CollageDropHook,
        hover: Rc<dyn Fn(bool)>,
    ) {
        let mut i = self.inner.borrow_mut();
        i.add_collage = Some(add_as);
        i.add_to_collage = Some(add_to);
        i.collage_hover = Some(hover);
    }

    /// The editor reports which items the open project uses.
    pub(crate) fn used_handle(&self) -> Rc<dyn Fn(HashSet<MediaId>)> {
        let inner = Rc::clone(&self.inner);
        Rc::new(move |used| run_or_defer(&inner, move |i| i.set_used(used)))
    }

    /// A cloneable closure that starts an import; for event hooks that
    /// outlive borrows of the controller.
    pub(crate) fn import_handle(&self) -> Rc<dyn Fn(Vec<PathBuf>)> {
        let inner = Rc::clone(&self.inner);
        Rc::new(move |paths| run_or_defer(&inner, move |i| i.start_import(paths)))
    }
}

impl Inner {
    fn state(&self) -> Option<MainWindow> {
        self.window.upgrade()
    }

    fn mark_dirty(&mut self) {
        self.dirty = true;
    }

    fn sync_toolbar(&self) {
        if let Some(w) = self.state() {
            let s = w.global::<LibraryState>();
            s.set_descending(self.view.descending);
            s.set_sort_index(self.view.sort.index());
        }
    }

    /// Picks up layout changes that arrive without a `changed` callback
    /// (initial layout, panel shown again).
    fn poll_width(&mut self) {
        if let Some(w) = self.state() {
            let width = w.global::<LibraryState>().get_grid_width();
            if width > 0.0 {
                self.set_width(width);
            }
        }
    }

    fn set_width(&mut self, width: f32) {
        if (width - self.width).abs() > 0.5 {
            self.width = width;
            let c = library_view::list_columns(width);
            if let Some(w) = self.state() {
                let s = w.global::<LibraryState>();
                s.set_col_date(c.date);
                s.set_col_kind(c.kind);
                s.set_col_length(c.length);
                s.set_col_tags(c.tags);
                s.set_col_size(c.size);
            }
        }
        let columns = if self.list_mode {
            1
        } else {
            columns_for_width(width)
        };
        if columns != self.columns {
            self.columns = columns;
            self.rebuild_rows();
        }
    }

    fn set_list_mode(&mut self, on: bool) {
        self.list_mode = on;
        if let Some(w) = self.state() {
            w.global::<LibraryState>().set_list_mode(on);
        }
        self.columns = 0;
        self.set_width(self.width);
    }

    /// Items of the open project changed.
    fn set_used(&mut self, used: HashSet<MediaId>) {
        if used == self.used {
            return;
        }
        let changed: Vec<MediaId> = used.symmetric_difference(&self.used).copied().collect();
        self.used = used;
        if self.view.unused_only {
            self.dirty = true;
            return;
        }
        for id in changed {
            if let Some(&index) = self.index_of.get(&id) {
                let on = self.used.contains(&id);
                self.update_cell(index, |c| c.used = on);
            }
        }
    }

    /// Re-queries the catalogue and rebuilds the grid.
    fn refresh(&mut self) {
        self.dirty = false;
        self.last_refresh = Instant::now();
        let query = self.view.query(&self.used);
        let ids = match self.library.catalogue().query_ids(&query) {
            Ok(ids) => ids,
            Err(e) => {
                warn!(error = %e, "library query failed");
                return;
            }
        };
        self.index_of = ids.iter().enumerate().map(|(i, id)| (*id, i)).collect();
        self.ids = ids;
        let total = self.library.catalogue().len().unwrap_or(0);
        {
            let cat = self.library.catalogue();
            self.folders = cat.folders().unwrap_or_default();
            self.tags = cat.tags().unwrap_or_default();
        }
        // The open folder may have been deleted.
        if let Some(f) = self.view.folder
            && !self.folders.iter().any(|x| x.id == f)
        {
            self.view.folder = None;
        }
        if let Some(w) = self.state() {
            w.global::<LibraryState>()
                .set_total_count(i32::try_from(total).unwrap_or(i32::MAX));
        }
        self.sync_organise();
        self.selection.retain_existing(&self.ids);
        self.rebuild_rows();
        self.sync_selection_count();
        self.refresh_inspector();
    }

    /// Breadcrumb, folder choices, tags and filter state for the UI.
    fn sync_organise(&self) {
        let Some(w) = self.state() else { return };
        let s = w.global::<LibraryState>();
        let crumbs: Vec<Crumb> = library_view::crumbs(&self.folders, self.view.folder)
            .into_iter()
            .map(|(id, name)| Crumb {
                id: id.map_or(-1, folder_int),
                name: name.into(),
            })
            .collect();
        s.set_crumbs(ModelRc::new(VecModel::from(crumbs)));
        let choices: Vec<FolderChoice> = library_view::folder_tree(&self.folders)
            .into_iter()
            .map(|(id, depth, name)| FolderChoice {
                id: folder_int(id),
                title: format!("{}{name}", "    ".repeat(depth)).into(),
            })
            .collect();
        s.set_folder_choices(ModelRc::new(VecModel::from(choices)));
        s.set_searching(self.view.searching());
        s.set_tag_filter_count(to_i32(self.view.tags.len()));
        s.set_unused_only(self.view.unused_only);
        self.sync_tags();
    }

    /// Tags with their filter and selection state.
    fn sync_tags(&self) {
        let Some(w) = self.state() else { return };
        let records: Vec<MediaRecord> = {
            let cat = self.library.catalogue();
            self.selection
                .ids
                .iter()
                .filter_map(|id| cat.get(*id).ok())
                .collect()
        };
        let lists: Vec<&[TagId]> = records.iter().map(|r| r.organise.tags.as_slice()).collect();
        let views: Vec<TagView> = self
            .tags
            .iter()
            .map(|(t, n)| TagView {
                id: tag_int(t.id),
                label: t.label.clone().into(),
                color: i32::from(t.color),
                count: i32::try_from(*n).unwrap_or(i32::MAX),
                filtering: self.view.tags.contains(&t.id),
                state: if lists.is_empty() {
                    0
                } else {
                    i32::from(library_view::tag_state(&lists, t.id))
                },
            })
            .collect();
        w.global::<LibraryState>()
            .set_tags(ModelRc::new(VecModel::from(views)));
    }

    /// Folder rows for the open folder (none while searching).
    fn folder_rows_models(&self) -> Vec<GridRow> {
        if self.view.searching() {
            return Vec::new();
        }
        let children = library_view::child_folders(&self.folders, self.view.folder);
        let cat = self.library.catalogue();
        let cells: Vec<FolderCell> = children
            .iter()
            .map(|f| {
                let n = cat
                    .count(&Query {
                        folder: FolderScope::Within(Some(f.id)),
                        ..Query::all()
                    })
                    .unwrap_or(0);
                FolderCell {
                    id: folder_int(f.id),
                    name: f.name.clone().into(),
                    count: i32::try_from(n).unwrap_or(i32::MAX),
                }
            })
            .collect();
        drop(cat);
        cells
            .chunks(self.columns.max(1))
            .map(|chunk| GridRow {
                cells: ModelRc::default(),
                folders: ModelRc::new(VecModel::from(chunk.to_vec())),
            })
            .collect()
    }

    /// Creates empty cells; content is filled lazily when a cell is shown.
    fn rebuild_rows(&mut self) {
        self.thumbs.clear();
        let n_rows = row_count(self.ids.len(), self.columns);
        let folder_rows = self.folder_rows_models();
        self.folder_rows = folder_rows.len();
        let mut row_models = Vec::with_capacity(n_rows);
        let mut grid_rows = folder_rows;
        grid_rows.reserve(n_rows);
        for r in 0..n_rows {
            let start = r * self.columns;
            let end = (start + self.columns).min(self.ids.len());
            let cells: Vec<MediaCell> = (start..end)
                .map(|i| {
                    let id = self.ids[i];
                    let image = self.images.get(&id).cloned();
                    MediaCell {
                        index: i32::try_from(i).unwrap_or(0),
                        id: SharedString::from(id.to_string()),
                        pending: image.is_none(),
                        has_image: image.is_some(),
                        image: image.unwrap_or_default(),
                        selected: self.selection.ids.contains(&id),
                        focused: self.selection.focus == Some(i),
                        ..Default::default()
                    }
                })
                .collect();
            let model = Rc::new(VecModel::from(cells));
            grid_rows.push(GridRow {
                cells: ModelRc::from(Rc::clone(&model)),
                folders: ModelRc::default(),
            });
            row_models.push(model);
        }
        self.row_models = row_models;
        self.rows.set_vec(grid_rows);
        self.shown_focus = self.selection.focus;
    }

    fn cell(&self, index: usize) -> Option<(Rc<VecModel<MediaCell>>, usize, MediaCell)> {
        let row = self.row_models.get(row_of(index, self.columns))?;
        let col = index % self.columns.max(1);
        let cell = row.row_data(col)?;
        Some((Rc::clone(row), col, cell))
    }

    fn update_cell(&self, index: usize, f: impl FnOnce(&mut MediaCell)) {
        if let Some((row, col, mut cell)) = self.cell(index) {
            f(&mut cell);
            row.set_row_data(col, cell);
        }
    }

    fn cell_shown(&mut self, index: usize) {
        let Some(id) = self.ids.get(index).copied() else {
            return;
        };
        for old in self.thumbs.shown(index) {
            self.update_cell(old, |c| {
                c.image = slint::Image::default();
                c.has_image = false;
            });
            if let Some(old_id) = self.ids.get(old) {
                self.images.remove(old_id);
                self.library.demote_thumb(*old_id, ThumbLevel::Small);
            }
        }
        self.populate(index, id);
    }

    /// Fills a cell from its catalogue record and requests its thumbnail.
    fn populate(&mut self, index: usize, id: MediaId) {
        let Ok(record) = self.library.catalogue().get(id) else {
            return;
        };
        // The library itself skips audio, placeholders and failed items; we
        // only avoid asking while the probe is still pending.
        let thumb = if record.probe == ProbeState::Pending {
            None
        } else {
            self.library
                .request_thumb(id, ThumbLevel::Small, Priority::Interactive)
        };
        let image = match self.images.get(&id) {
            Some(img) => Some(img.clone()),
            None => {
                let loaded = thumb.and_then(|p| slint::Image::load_from_path(&p).ok());
                if let Some(img) = &loaded {
                    self.images.insert(id, img.clone());
                }
                loaded
            }
        };
        let selected = self.selection.ids.contains(&id);
        let focused = self.selection.focus == Some(index);
        let used = self.used.contains(&id);
        let tags: Vec<&Tag> = record
            .organise
            .tags
            .iter()
            .filter_map(|t| self.tags.iter().find(|(x, _)| x.id == *t).map(|(x, _)| x))
            .collect();
        let place = if self.view.searching() {
            library_view::folder_path(&self.folders, record.organise.folder)
        } else {
            String::new()
        };
        self.update_cell(index, |c| {
            fill_cell(c, &record);
            c.used = used;
            c.tag_colors = ModelRc::new(VecModel::from(
                tags.iter()
                    .take(3)
                    .map(|t| i32::from(t.color))
                    .collect::<Vec<_>>(),
            ));
            c.tag_text = tags
                .iter()
                .map(|t| t.label.as_str())
                .collect::<Vec<_>>()
                .join(", ")
                .into();
            c.place = place.into();
            c.selected = selected;
            c.focused = focused;
            if let Some(img) = image {
                c.image = img;
                c.has_image = true;
            }
        });
    }

    // ----- selection, marquee, drag ------------------------------------------

    fn set_selection_from(&mut self, before: &std::collections::HashSet<MediaId>) {
        let changed: Vec<MediaId> = before
            .symmetric_difference(&self.selection.ids)
            .copied()
            .collect();
        for id in changed {
            if let Some(&index) = self.index_of.get(&id) {
                let on = self.selection.ids.contains(&id);
                self.update_cell(index, |c| c.selected = on);
            }
        }
        self.sync_focus();
        self.sync_selection_count();
        self.refresh_inspector();
    }

    /// Moves the `focused` flag in the model to the selection's focus.
    fn sync_focus(&mut self) {
        let focus = self.selection.focus;
        if focus == self.shown_focus {
            return;
        }
        if let Some(old) = self.shown_focus {
            self.update_cell(old, |c| c.focused = false);
        }
        if let Some(new) = focus {
            self.update_cell(new, |c| c.focused = true);
        }
        self.shown_focus = focus;
    }

    /// Tells the grid which row to scroll into view.
    fn reveal_focus(&self) {
        let (Some(w), Some(f)) = (self.state(), self.selection.focus) else {
            return;
        };
        let s = w.global::<LibraryState>();
        s.set_focused_row(to_i32(self.folder_rows + row_of(f, self.columns)));
        s.set_focus_token(s.get_focus_token().wrapping_add(1));
    }

    fn grid_navigate(&mut self, nav: i32, mode: i32, page_rows: i32) {
        let nav = match nav {
            0 => GridNav::Left,
            1 => GridNav::Right,
            2 => GridNav::Up,
            3 => GridNav::Down,
            4 => GridNav::Home,
            5 => GridNav::End,
            6 => GridNav::PageUp,
            _ => GridNav::PageDown,
        };
        let mode = match mode {
            1 => KeyMode::Extend,
            2 => KeyMode::FocusOnly,
            _ => KeyMode::Replace,
        };
        // The first key press after entering only lands on the entry item.
        let target = match self.selection.focus {
            Some(from) => grid_nav(
                from,
                self.ids.len(),
                self.columns,
                usize::try_from(page_rows).unwrap_or(1),
                nav,
            ),
            None => self.selection.entry_focus(&self.ids),
        };
        let Some(target) = target else { return };
        let before = self.selection.ids.clone();
        self.selection.key_select(&self.ids, target, mode);
        self.set_selection_from(&before);
        self.reveal_focus();
    }

    fn grid_toggle_focused(&mut self) {
        if self.selection.focus.is_none() {
            self.selection.focus = self.selection.entry_focus(&self.ids);
        }
        let before = self.selection.ids.clone();
        self.selection.toggle_focused(&self.ids);
        self.set_selection_from(&before);
        self.reveal_focus();
    }

    /// Enter: the selection goes to the timeline; with nothing selected,
    /// the focused item does.
    fn grid_activate(&self) {
        let mut ids = self.selection.ordered(&self.ids);
        if ids.is_empty()
            && let Some(id) = self.selection.focus.and_then(|f| self.ids.get(f))
        {
            ids.push(*id);
        }
        if let (false, Some(hook)) = (ids.is_empty(), self.add_to_timeline.clone()) {
            hook(ids);
        }
    }

    fn grid_focus_entered(&mut self) {
        if self.selection.focus.is_none() {
            self.selection.focus = self.selection.entry_focus(&self.ids);
        }
        self.sync_focus();
        self.reveal_focus();
    }

    fn sync_selection_count(&self) {
        if let Some(w) = self.state() {
            let s = w.global::<LibraryState>();
            s.set_selected_count(to_i32(self.selection.ids.len()));
            s.set_selected_cloud_count(to_i32(self.selected_placeholders().len()));
        }
    }

    /// Selected items whose bytes are still in the cloud.
    fn selected_placeholders(&self) -> Vec<MediaId> {
        let cat = self.library.catalogue();
        self.selection
            .ids
            .iter()
            .filter(|id| {
                cat.get(**id)
                    .is_ok_and(|r| r.cloud_state == clipforge_library::CloudState::Placeholder)
            })
            .copied()
            .collect()
    }

    fn download_selected(&mut self) {
        if self.download.is_some() {
            return;
        }
        let ids = self.selected_placeholders();
        if ids.is_empty() {
            return;
        }
        let handle = self.library.download(ids);
        self.download = Some(handle.token);
    }

    fn cancel_download(&self) {
        if let Some(token) = &self.download {
            token.cancel();
        }
    }

    fn cell_pressed(&mut self, index: usize, shift: bool, toggle: bool) {
        let before = self.selection.ids.clone();
        let already = self
            .ids
            .get(index)
            .is_some_and(|id| self.selection.ids.contains(id));
        let mut select_on_release = false;
        if shift || toggle {
            self.selection.click(&self.ids, index, shift, toggle);
        } else if already {
            // Keep the group so it can be dragged; plain-select on release if no drag happens.
            select_on_release = true;
        } else {
            self.selection.click(&self.ids, index, false, false);
        }
        self.selection.focus = Some(index);
        self.set_selection_from(&before);
        self.press = Some(Press {
            index,
            start: None,
            dragging: false,
            select_on_release,
        });
    }

    fn cell_drag_moved(&mut self, index: usize, x: f32, y: f32) {
        let Some(press) = self.press.as_mut() else {
            return;
        };
        if press.index != index {
            return;
        }
        let start = *press.start.get_or_insert((x, y));
        if !press.dragging {
            if (x - start.0).abs().max((y - start.1).abs()) < library_view::DRAG_THRESHOLD {
                return;
            }
            press.dragging = true;
            press.select_on_release = false;
        }
        let count = self.selection.ordered(&self.ids).len();
        let over = self.strip_x_for(x, y);
        let over_collage = self.collage_point_for(x, y).is_some();
        if let Some(w) = self.state() {
            let sh = w.global::<Shell>();
            sh.set_drag_active(true);
            sh.set_drag_x(x);
            sh.set_drag_y(y);
            sh.set_drag_count(to_i32(count));
            sh.set_drag_over_timeline(over.is_some() || over_collage);
        }
        if let Some(hook) = self.drop_hover.clone() {
            hook(over);
        }
        if let Some(hook) = self.collage_hover.clone() {
            hook(over_collage);
        }
    }

    fn cell_released(&mut self, index: usize, x: f32, y: f32) {
        let Some(press) = self.press.take() else {
            return;
        };
        if press.index != index {
            return;
        }
        if press.dragging {
            if let Some(w) = self.state() {
                let sh = w.global::<Shell>();
                sh.set_drag_active(false);
                sh.set_drag_over_timeline(false);
            }
            if let Some(hook) = self.drop_hover.clone() {
                hook(None);
            }
            if let Some(hook) = self.collage_hover.clone() {
                hook(false);
            }
            // Dropped on the collage in the inspector: into its cells.
            if let (Some(at), Some(add)) =
                (self.collage_point_for(x, y), self.add_to_collage.clone())
            {
                let ids = self.selection.ordered(&self.ids);
                if !ids.is_empty() {
                    add(ids, Some(at));
                }
                return;
            }
            // Dropped on a folder tile or a breadcrumb: move there.
            let target = self.state().map_or(-2, |w| {
                let s = w.global::<LibraryState>();
                let t = s.get_drop_folder();
                s.set_drop_folder(-2);
                t
            });
            if target >= -1 {
                self.move_selection_to(target);
                return;
            }
            if let (Some(strip_x), Some(insert)) =
                (self.strip_x_for(x, y), self.drop_insert.clone())
            {
                let ids = self.selection.ordered(&self.ids);
                if !ids.is_empty() {
                    insert(ids, strip_x);
                }
            }
        } else if press.select_on_release {
            let before = self.selection.ids.clone();
            self.selection.click(&self.ids, index, false, false);
            self.set_selection_from(&before);
        }
    }

    /// If the window point is over the inspector's collage canvas (a
    /// collage is selected), the point as fractions of the canvas.
    fn collage_point_for(&self, x: f32, y: f32) -> Option<(f32, f32)> {
        let w = self.state()?;
        let s = w.global::<crate::ui::EditorState>();
        if !s.get_has_collage_target() {
            return None;
        }
        let r = s.get_collage_drop_rect();
        (r.width > 0.0
            && r.height > 0.0
            && x >= r.x
            && x <= r.x + r.width
            && y >= r.y
            && y <= r.y + r.height)
            .then(|| ((x - r.x) / r.width, (y - r.y) / r.height))
    }

    /// If the window point is over the timeline strip, its x in strip content pixels.
    fn strip_x_for(&self, x: f32, y: f32) -> Option<f32> {
        let w = self.state()?;
        let r = w.get_editor_strip_rect();
        (x >= r.x && x <= r.x + r.width && y >= r.y && y <= r.y + r.height)
            .then_some(x - r.x + r.scroll)
    }

    fn marquee_start(&mut self, x: f32, y: f32, additive: bool) {
        let before = self.selection.ids.clone();
        if !additive {
            self.selection.clear();
            self.set_selection_from(&before);
        }
        self.marquee = Some(Marquee {
            start: (x, y),
            base: self.selection.ids.clone(),
            additive,
        });
        if let Some(w) = self.state() {
            w.global::<LibraryState>().set_marquee_visible(false);
        }
    }

    fn marquee_move(&mut self, x: f32, y: f32) {
        let Some(m) = self.marquee.clone() else {
            return;
        };
        let (sx, sy) = m.start;
        // Grid coordinates below the folder rows.
        let row_h = if self.list_mode {
            library_view::LIST_ROW_HEIGHT
        } else {
            library_view::ROW_HEIGHT
        };
        #[allow(clippy::cast_precision_loss)]
        let off = self.folder_rows as f32 * row_h;
        let (a, b) = ((m.start.0, m.start.1 - off), (x, y - off));
        let hits = if self.list_mode {
            library_view::rows_in_band(self.ids.len(), a.1, b.1)
        } else {
            library_view::cells_in_rect(self.ids.len(), self.columns, a, b)
        };
        let before = self.selection.ids.clone();
        self.selection
            .marquee(&self.ids, &hits, &m.base, m.additive);
        self.set_selection_from(&before);
        if let Some(w) = self.state() {
            let s = w.global::<LibraryState>();
            s.set_marquee_visible(true);
            s.set_marquee_x(sx.min(x));
            s.set_marquee_y(sy.min(y));
            s.set_marquee_w((x - sx).abs());
            s.set_marquee_h((y - sy).abs());
        }
    }

    fn marquee_end(&mut self) {
        self.marquee = None;
        if let Some(w) = self.state() {
            w.global::<LibraryState>().set_marquee_visible(false);
        }
    }

    /// Ctrl/Cmd+A in the library: select every visible item.
    fn select_all(&mut self) {
        let before = self.selection.ids.clone();
        self.selection.ids.extend(self.ids.iter().copied());
        self.set_selection_from(&before);
    }

    /// Escape in the library: drop the selection.
    fn clear_selection(&mut self) {
        let before = self.selection.ids.clone();
        self.selection.clear();
        self.set_selection_from(&before);
    }

    /// Escape during a drag: abandon it without dropping anything.
    fn cancel_drag(&mut self) {
        let Some(press) = self.press.take() else {
            return;
        };
        if press.dragging {
            if let Some(w) = self.state() {
                let sh = w.global::<Shell>();
                sh.set_drag_active(false);
                sh.set_drag_over_timeline(false);
            }
            if let Some(hook) = self.drop_hover.clone() {
                hook(None);
            }
            if let Some(hook) = self.collage_hover.clone() {
                hook(false);
            }
        }
        self.marquee_end();
    }

    fn refresh_inspector(&self) {
        let Some(w) = self.state() else { return };
        let s = w.global::<LibraryState>();
        let single = if self.selection.ids.len() == 1 {
            self.selection.ids.iter().next().copied()
        } else {
            None
        };
        let record = single.and_then(|id| self.library.catalogue().get(id).ok());
        match record {
            None => {
                s.set_inspector(InspectorInfo::default());
                s.set_inspector_has_image(false);
            }
            Some(record) => {
                s.set_inspector(inspector_info(&record, &self.tags));
                let path = self.library.request_thumb(
                    record.id,
                    ThumbLevel::Medium,
                    Priority::Interactive,
                );
                match path.and_then(|p| slint::Image::load_from_path(&p).ok()) {
                    Some(img) => {
                        s.set_inspector_image(img);
                        s.set_inspector_has_image(true);
                    }
                    None => s.set_inspector_has_image(false),
                }
            }
        }
    }

    fn pump_events(&mut self) {
        let events: Vec<LibraryEvent> = self.library.events().try_iter().collect();
        if events.is_empty() {
            return;
        }
        let Some(w) = self.state() else { return };
        let s = w.global::<LibraryState>();
        for ev in events {
            match ev {
                LibraryEvent::ImportStarted { total } => {
                    s.set_status_kind(1);
                    s.set_import_total(to_i32(total));
                    s.set_import_done(0);
                }
                LibraryEvent::ImportProgress { done, total } => {
                    s.set_status_kind(2);
                    s.set_import_done(to_i32(done));
                    s.set_import_total(to_i32(total));
                }
                LibraryEvent::ItemsAdded(_) => self.dirty = true,
                LibraryEvent::RescanFinished {
                    added,
                    missing,
                    found,
                } => {
                    debug!(added, missing, found, "rescan finished");
                    if added + missing > 0 {
                        s.set_status_kind(7);
                        s.set_rescan_added(to_i32(added));
                        s.set_rescan_missing(to_i32(missing));
                    }
                    self.dirty = true;
                }
                LibraryEvent::ImportFinished {
                    added,
                    existing,
                    failed,
                } => {
                    debug!(added, existing, failed, "import finished");
                    s.set_status_kind(3);
                    s.set_import_added(to_i32(added));
                    s.set_import_existing(to_i32(existing));
                    self.dirty = true;
                }
                LibraryEvent::ItemUpdated(id) => {
                    if let Some(&index) = self.index_of.get(&id)
                        && self.thumbs.contains(index)
                    {
                        self.populate(index, id);
                    }
                    if self.selection.ids.len() == 1 && self.selection.ids.contains(&id) {
                        self.refresh_inspector();
                    }
                    // Sorting by date may change once capture time is known.
                    self.dirty = true;
                }
                LibraryEvent::DownloadProgress {
                    files_done,
                    files_total,
                    bytes_done,
                    bytes_total,
                } => {
                    s.set_status_kind(4);
                    s.set_download_files_done(to_i32(files_done));
                    s.set_download_files_total(to_i32(files_total));
                    s.set_download_bytes_done(format::bytes(bytes_done).into());
                    s.set_download_bytes_total(format::bytes(bytes_total).into());
                    #[allow(clippy::cast_precision_loss)]
                    s.set_download_progress(if bytes_total > 0 {
                        (bytes_done as f64 / bytes_total as f64) as f32
                    } else {
                        0.0
                    });
                }
                LibraryEvent::DownloadFinished {
                    downloaded,
                    failed,
                    cancelled,
                } => {
                    s.set_status_kind(if cancelled { 6 } else { 5 });
                    s.set_download_files_done(to_i32(downloaded));
                    s.set_download_failed(to_i32(failed));
                    self.download = None;
                    self.dirty = true;
                    // Downloaded items can go on the timeline now.
                    self.sync_selection_count();
                }
                LibraryEvent::ThumbReady { id, level, path } => match level {
                    ThumbLevel::Small => {
                        if let Some(&index) = self.index_of.get(&id)
                            && self.thumbs.contains(index)
                            && let Ok(img) = slint::Image::load_from_path(&path)
                        {
                            self.images.insert(id, img.clone());
                            self.update_cell(index, |c| {
                                c.image = img;
                                c.has_image = true;
                                c.pending = false;
                            });
                        }
                    }
                    ThumbLevel::Medium => {
                        if self.selection.ids.len() == 1
                            && self.selection.ids.contains(&id)
                            && let Ok(img) = slint::Image::load_from_path(&path)
                        {
                            s.set_inspector_image(img);
                            s.set_inspector_has_image(true);
                        }
                    }
                    ThumbLevel::Preview => {
                        self.focus_preview_ready(id, &path);
                        if let Some(hook) = self.preview_ready.clone() {
                            hook(id, path);
                        }
                    }
                },
                LibraryEvent::ThumbFailed { id, level, message } => {
                    debug!(%id, ?level, message, "thumbnail failed");
                    if let Some(&index) = self.index_of.get(&id) {
                        self.update_cell(index, |c| c.pending = false);
                    }
                }
            }
        }
    }

    /// Imports land in the open folder.
    fn start_import(&self, paths: Vec<PathBuf>) {
        if paths.is_empty() {
            return;
        }
        debug!(count = paths.len(), "import requested");
        self.library.import_into(paths, self.view.folder);
    }

    // ----- folders, tags, fixes --------------------------------------------

    fn open_folder(&mut self, id: i32) {
        self.view.folder = folder_from_int(id);
        let before = self.selection.ids.clone();
        self.selection.clear();
        self.set_selection_from(&before);
        self.refresh();
    }

    fn new_folder(&mut self) {
        let Some(w) = self.state() else { return };
        let name = w
            .global::<crate::ui::Strings>()
            .get_new_folder()
            .to_string();
        let created = self.library.catalogue().create_folder(
            self.view.folder,
            &name,
            clipforge_library::now_ms(),
        );
        match created {
            Ok(f) => {
                // Folders only show without a search or filter.
                self.view.search.clear();
                self.view.filter = library_view::KindFilter::All;
                self.view.tags.clear();
                self.view.unused_only = false;
                let s = w.global::<LibraryState>();
                s.set_search_text(SharedString::default());
                s.set_filter_index(0);
                s.set_renaming_folder(folder_int(f.id));
                self.refresh();
            }
            Err(e) => warn!(error = %e, "cannot create folder"),
        }
    }

    fn rename_folder(&mut self, id: i32, name: &str) {
        if let (Some(f), false) = (folder_from_int(id), name.trim().is_empty()) {
            let _ = self.library.catalogue().rename_folder(f, name);
        }
        if let Some(w) = self.state() {
            w.global::<LibraryState>().set_renaming_folder(-1);
        }
        self.refresh();
    }

    fn delete_folder(&mut self, id: i32) {
        if let Some(f) = folder_from_int(id) {
            let _ = self.library.catalogue().delete_folder(f);
        }
        self.refresh();
    }

    /// Moves the selection into a folder (-1: the top level).
    fn move_selection_to(&mut self, id: i32) {
        let ids = self.selection.ordered(&self.ids);
        if ids.is_empty() {
            return;
        }
        if let Err(e) = self
            .library
            .catalogue()
            .set_folder(&ids, folder_from_int(id))
        {
            warn!(error = %e, "cannot move to folder");
        }
        self.refresh();
    }

    fn create_tag(&mut self, label: &str, color: i32) {
        let label = label.trim();
        if label.is_empty() {
            return;
        }
        let assign = self
            .state()
            .is_some_and(|w| w.global::<LibraryState>().get_tag_assign_mode());
        let created = self.library.catalogue().create_tag(
            label,
            u8::try_from(color).unwrap_or(0),
            clipforge_library::now_ms(),
        );
        match created {
            Ok(tag) if assign => {
                let ids = self.selection.ordered(&self.ids);
                let _ = self.library.catalogue().set_tag(&ids, tag.id, true);
            }
            Ok(_) => {}
            Err(e) => warn!(error = %e, "cannot create tag"),
        }
        self.refresh();
    }

    /// Adds the tag to every selected item, or removes it when all have it.
    fn toggle_tag_on_selection(&mut self, tag: TagId) {
        let ids = self.selection.ordered(&self.ids);
        if ids.is_empty() {
            return;
        }
        let all = {
            let cat = self.library.catalogue();
            ids.iter()
                .all(|id| cat.get(*id).is_ok_and(|r| r.organise.tags.contains(&tag)))
        };
        let _ = self.library.catalogue().set_tag(&ids, tag, !all);
        self.refresh();
    }

    /// Right-click: the item joins the selection first (alone, unless it
    /// is already part of it).
    fn cell_context(&mut self, index: usize) {
        let Some(id) = self.ids.get(index).copied() else {
            return;
        };
        if !self.selection.ids.contains(&id) {
            let before = self.selection.ids.clone();
            self.selection.click(&self.ids, index, false, false);
            self.set_selection_from(&before);
        }
        self.sync_tags();
        self.sync_menu_flags();
    }

    fn rotate_selection(&mut self, turns: i32) {
        let ids = self.selection.ordered(&self.ids);
        if ids.is_empty() {
            return;
        }
        if let Err(e) = self.library.rotate(&ids, turns) {
            warn!(error = %e, "cannot rotate");
        }
        for id in &ids {
            self.images.remove(id);
        }
        self.fixed(&ids);
        self.refresh();
    }

    fn set_captured(&mut self, ms: Option<i64>) {
        let ids = self.selection.ordered(&self.ids);
        if ids.is_empty() {
            return;
        }
        if let Err(e) = self.library.catalogue().set_captured_override(&ids, ms) {
            warn!(error = %e, "cannot set the capture date");
        }
        self.fixed(&ids);
        self.refresh();
    }

    /// Tells the editor about items whose date or rotation changed.
    fn fixed(&self, ids: &[MediaId]) {
        let Some(hook) = self.media_fixed.clone() else {
            return;
        };
        let refs: Vec<clipforge_core::MediaRef> = {
            let cat = self.library.catalogue();
            ids.iter()
                .filter_map(|id| cat.get(*id).ok())
                .filter_map(|r| crate::editor_view::media_ref_for(&r))
                .collect()
        };
        if !refs.is_empty() {
            hook(refs);
        }
    }

    fn remove_selected(&mut self) {
        let ids = self.selection.ordered(&self.ids);
        if ids.is_empty() {
            return;
        }
        if let Err(e) = self.library.remove(&ids) {
            warn!(error = %e, "remove failed");
        }
        self.selection.clear();
        self.refresh();
    }

    fn reveal_selected(&self) {
        if let Some(record) = self
            .selection
            .ids
            .iter()
            .next()
            .and_then(|id| self.library.catalogue().get(*id).ok())
            && let Err(e) = clipforge_platform::reveal_in_file_manager(&record.path)
        {
            warn!(error = %e, "reveal failed");
        }
    }
}

fn to_i32(n: usize) -> i32 {
    i32::try_from(n).unwrap_or(i32::MAX)
}

fn folder_int(f: FolderId) -> i32 {
    i32::try_from(f.0).unwrap_or(-2)
}

/// `-1` (or anything negative): the top level.
fn folder_from_int(id: i32) -> Option<FolderId> {
    (id >= 0).then(|| FolderId(i64::from(id)))
}

fn tag_int(t: TagId) -> i32 {
    i32::try_from(t.0).unwrap_or(-1)
}

fn kind_code(kind: MediaKind) -> i32 {
    match kind {
        MediaKind::Photo => 0,
        MediaKind::Video => 1,
        MediaKind::Audio => 2,
        MediaKind::Unknown => 3,
    }
}

fn fill_cell(c: &mut MediaCell, r: &MediaRecord) {
    c.title = SharedString::from(r.file_name());
    c.kind = kind_code(r.kind);
    c.cloud = r.cloud_state == clipforge_library::CloudState::Placeholder;
    c.failed = matches!(r.probe, ProbeState::Failed(_));
    c.pending = r.probe == ProbeState::Pending && !c.cloud;
    c.missing = r.organise.missing;
    c.date = SharedString::from(format::date_utc(r.sort_time_ms()));
    c.length = SharedString::from(
        r.info
            .as_ref()
            .and_then(|i| i.duration)
            .map(format::duration)
            .unwrap_or_default(),
    );
    c.size = SharedString::from(format::bytes(r.fingerprint.size));
    c.subtitle = SharedString::from(match &r.info {
        Some(info) => match (info.duration, info.display_size()) {
            (Some(d), _) => format::duration(d),
            (None, Some((w, h))) => format::dimensions(w, h),
            _ => String::new(),
        },
        None => String::new(),
    });
}

fn inspector_info(r: &MediaRecord, tags: &[(Tag, u64)]) -> InspectorInfo {
    let (y, m, d, h, min) = format::civil_utc(r.sort_time_ms());
    let info = r.info.as_ref();
    let status_kind = if r.cloud_state == clipforge_library::CloudState::Placeholder {
        3
    } else {
        match r.probe {
            ProbeState::Pending => 0,
            ProbeState::Done => 1,
            ProbeState::Failed(_) => 2,
        }
    };
    InspectorInfo {
        visible: true,
        title: SharedString::from(r.file_name()),
        kind: kind_code(r.kind),
        dimensions: SharedString::from(
            info.and_then(clipforge_media::MediaInfo::display_size)
                .map(|(w, h)| format::dimensions(w, h))
                .unwrap_or_default(),
        ),
        duration: SharedString::from(
            info.and_then(|i| i.duration)
                .map(format::duration)
                .unwrap_or_default(),
        ),
        captured: SharedString::from(format::date_time_utc(r.sort_time_ms())),
        codec: SharedString::from(info.map(|i| i.codec.clone()).unwrap_or_default()),
        size: SharedString::from(format::bytes(r.fingerprint.size)),
        path: SharedString::from(r.path.display().to_string()),
        status_kind,
        error: SharedString::from(match &r.probe {
            ProbeState::Failed(m) => m.clone(),
            _ => String::new(),
        }),
        hdr: info.is_some_and(clipforge_media::MediaInfo::is_hdr),
        tags: ModelRc::new(VecModel::from(
            r.organise
                .tags
                .iter()
                .filter_map(|t| tags.iter().find(|(x, _)| x.id == *t))
                .map(|(t, _)| TagChip {
                    id: tag_int(t.id),
                    label: t.label.clone().into(),
                    color: i32::from(t.color),
                })
                .collect::<Vec<_>>(),
        )),
        captured_edited: r.organise.captured_override_ms.is_some(),
        rotation_edited: r.organise.rotation_override.is_some(),
        focus_set: r.organise.focus.is_some(),
        date: crate::ui::Date {
            year: i32::try_from(y).unwrap_or(2000),
            month: i32::try_from(m).unwrap_or(1),
            day: i32::try_from(d).unwrap_or(1),
        },
        time: crate::ui::Time {
            hour: i32::try_from(h).unwrap_or(0),
            minute: i32::try_from(min).unwrap_or(0),
            second: 0,
        },
    }
}
