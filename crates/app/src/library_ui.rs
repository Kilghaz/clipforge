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
    self, GridSelection, ThumbWindow, ViewState, columns_for_width, row_count, row_of,
};
use crate::reentry::run_or_defer;
use crate::ui::{
    Crumb, FolderCell, FolderChoice, GridRow, InspectorInfo, LibraryState, MainWindow, MediaCell,
    TagChip, TagView,
};

/// How many cells keep a decoded thumbnail in memory.
const THUMB_WINDOW: usize = 800;
/// Minimum interval between grid rebuilds while events stream in.
const REFRESH_INTERVAL: Duration = Duration::from_millis(150);

mod crop;
mod folder_delete;
mod organise;
mod picker;
mod picture;
mod retouch;
mod selection;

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
    /// The picture the editor's picture menu acts on (collage cell).
    picture: Option<MediaId>,
    /// Cell that currently carries `focused` in the model.
    shown_focus: Option<usize>,
    dirty: bool,
    last_refresh: Instant,
    /// Editor hook: add these library items to the timeline.
    add_to_timeline: Option<Rc<dyn Fn(Vec<MediaId>)>>,
    /// Editor hook: a preview-size thumbnail is ready.
    preview_ready: Option<PreviewThumbHook>,
    /// Editor hook: drag hover over the strip (`Some(x)` in strip content px) or leave.
    drop_hover: Option<DropHoverHook>,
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
    /// Tells the editor which items the library updated (relinked, missing,
    /// found again), so the open project follows their paths (#43).
    library_updated: Option<Rc<dyn Fn(Vec<MediaId>)>>,
    /// The file dialogs of the import buttons (replaceable in tests).
    picker: picker::Picker,
    /// Editor hook: "Add as collage".
    add_collage: Option<Rc<dyn Fn(Vec<MediaId>)>>,
    /// Editor hook: into the selected collage (at a point of its canvas).
    add_to_collage: Option<CollageDropHook>,
    /// Editor hook: a library drag is over the collage canvas.
    collage_hover: Option<Rc<dyn Fn(bool)>>,
    /// Editor hook: select and show the clips using these items.
    show_in_timeline: Option<Rc<dyn Fn(Vec<MediaId>)>>,
    /// #23: the folder waiting for the delete confirmation.
    pending_folder_delete: Option<FolderId>,
    /// When the status line started showing a result (import done,
    /// download done, rescan); it goes back to the selection count after
    /// `RESULT_VISIBLE` or on the next selection change.
    result_since: Option<Instant>,
    /// The crop area window is open for this photo.
    crop_edit: Option<crop::CropWindowEdit>,
    /// The crop area window (created hidden at start).
    crop_window: Option<crate::ui::CropAreaWindow>,
    /// The remove objects window is open for this photo.
    retouch: Option<retouch::RetouchEdit>,
    /// The remove objects window (created hidden at start).
    retouch_window: Option<crate::ui::RetouchWindow>,
    /// Backends and the cleaned folder (set by `connect_retouch`).
    retouch_env: Option<retouch::RetouchEnv>,
    /// Editor hook: the open project's frame shape (16:9 when unset).
    frame_aspect: Option<Rc<dyn Fn() -> clipforge_core::Aspect>>,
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

/// How long an import or download result stays in the status line.
const RESULT_VISIBLE: Duration = Duration::from_secs(8);

/// Callback that adds library items to the selected collage, before the
/// cell at a canvas point (fractions) or at the end.
pub(crate) type CollageDropHook = Rc<dyn Fn(Vec<MediaId>, Option<(f32, f32)>)>;

/// Callback that inserts library items into the timeline at a strip x.
type DropInsertHook = Rc<dyn Fn(Vec<MediaId>, f32, f32)>;
/// Library drag over the strip: (content x, strip-local y), `None` off it.
pub(crate) type DropHoverHook = Rc<dyn Fn(Option<(f32, f32)>)>;
/// Preview thumbnail made (`Some`) or failed (`None`), for the editor.
type PreviewThumbHook = Rc<dyn Fn(MediaId, Option<PathBuf>)>;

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
            picture: None,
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
            library_updated: None,
            picker: picker::system_picker(window.as_weak()),
            add_collage: None,
            add_to_collage: None,
            collage_hover: None,
            show_in_timeline: None,
            pending_folder_delete: None,
            crop_edit: None,
            crop_window: None,
            retouch: None,
            retouch_window: None,
            retouch_env: None,
            frame_aspect: None,
            result_since: None,
        }));
        let crop_window = crop::create_window(&inner);
        inner.borrow_mut().crop_window = crop_window;
        let retouch_window = retouch::create_window(&inner);
        inner.borrow_mut().retouch_window = retouch_window;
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
        // the controller, then import once the dialog is closed.
        for (kind, set) in [
            (picker::PickKind::Files, true),
            (picker::PickKind::Folders, false),
        ] {
            let inner = Rc::clone(&inner);
            let handler = move || {
                let pick = Rc::clone(&inner.borrow().picker);
                let picked = pick(kind);
                run_or_defer(&inner, move |i| i.start_import(picked));
            };
            if set {
                state.on_add_files(handler);
            } else {
                state.on_add_folder(handler);
            }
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
        on!(on_grid_menu_key, |i| {
            if let Some(f) = i.selection.focus {
                i.cell_context(f);
            } else {
                i.sync_menu_flags();
            }
        });
        on!(on_show_in_timeline, |i| {
            let ids = i.selection.ordered(&i.ids);
            if let (false, Some(hook)) = (ids.is_empty(), i.show_in_timeline.clone()) {
                hook(ids);
            }
        });
        on!(on_add_selection_to_collage, |i| {
            let ids = i.selection.ordered(&i.ids);
            if let (false, Some(hook)) = (ids.is_empty(), i.add_to_collage.clone()) {
                hook(ids, None);
            }
        });
        on!(on_open_crop, |i| i.open_crop());
        on!(on_open_retouch, |i| i.open_retouch_selected());
        on!(on_restore_original, |i| i.restore_selected());
        on!(on_picture_open_crop, |i| i.picture_open_crop());
        on!(on_picture_rotate, |i, turns| i.picture_rotate(turns));
        on!(on_picture_toggle_tag, |i, id| i
            .picture_toggle_tag(TagId(i64::from(id))));
        on!(on_picture_reveal, |i| i.picture_reveal());
        on!(on_picture_show_in_library, |i| i.picture_show_in_library());
        on!(on_add_all_to_timeline, |i| {
            if let Some(hook) = i.add_to_timeline.clone() {
                hook(i.ids.clone());
            }
        });
        on!(on_open_folder, |i, id| i.open_folder(id));
        on!(on_new_folder, |i| i.new_folder());
        on!(on_rename_folder, |i, id, name| i.rename_folder(id, &name));
        on!(on_delete_folder, |i, id| i.request_delete_folder(id));
        on!(on_confirm_delete_folder_accepted, |i| i
            .confirm_delete_folder());
        on!(on_confirm_delete_folder_dismissed, |i| i
            .dismiss_delete_folder());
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
        on!(on_blurry_toggled, |i, on| {
            i.view.blurry_only = on;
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
                i.expire_result();
                i.pump_events();
                i.pump_retouch();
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
        preview_ready: PreviewThumbHook,
        drop_hover: DropHoverHook,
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

    /// The library tells the editor which items it updated (#43).
    pub(crate) fn connect_library_updated(&self, hook: Rc<dyn Fn(Vec<MediaId>)>) {
        self.inner.borrow_mut().library_updated = Some(hook);
    }

    /// Gives the remove objects window what it needs to run jobs: the
    /// decoders and the app's data folder (cleaned photos go to
    /// `<data>/cleaned`).
    pub(crate) fn connect_retouch(
        &self,
        backends: clipforge_media::Backends,
        data: &std::path::Path,
    ) {
        self.inner.borrow_mut().retouch_env = Some(retouch::RetouchEnv {
            backends: Arc::new(backends),
            cleaned_dir: retouch::cleaned_dir(data),
        });
    }

    /// Opens the remove objects window for a photo (no-op for anything
    /// else).
    pub(crate) fn open_retouch_handle(&self) -> Rc<dyn Fn(MediaId)> {
        let inner = Rc::clone(&self.inner);
        Rc::new(move |id| run_or_defer(&inner, move |i| i.open_retouch_for(id)))
    }

    /// Whether the remove objects window can open for this photo.
    pub(crate) fn can_retouch(record: &clipforge_library::MediaRecord) -> bool {
        retouch::can_retouch(record)
    }

    /// The crop area window asks the editor for the project's frame shape.
    pub(crate) fn connect_frame_aspect(&self, hook: Rc<dyn Fn() -> clipforge_core::Aspect>) {
        self.inner.borrow_mut().frame_aspect = Some(hook);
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

    /// "Show in timeline" goes to the editor.
    pub(crate) fn connect_show_in_timeline(&self, hook: Rc<dyn Fn(Vec<MediaId>)>) {
        self.inner.borrow_mut().show_in_timeline = Some(hook);
    }

    /// The editor reports which items the open project uses.
    pub(crate) fn used_handle(&self) -> Rc<dyn Fn(HashSet<MediaId>)> {
        let inner = Rc::clone(&self.inner);
        Rc::new(move |used| run_or_defer(&inner, move |i| i.set_used(used)))
    }

    /// Prepares the picture menu for `id` (a collage cell in the editor):
    /// fills `picture-can-crop` / `picture-tags` and remembers the picture
    /// the `picture-*` callbacks act on. Deferred when the library is busy.
    pub(crate) fn picture_menu_handle(&self) -> Rc<dyn Fn(MediaId)> {
        let inner = Rc::clone(&self.inner);
        Rc::new(move |id| run_or_defer(&inner, move |i| i.prepare_picture(id)))
    }

    /// Opens the crop area window for a photo (#26: from the timeline and
    /// the inspector). Deferred when the library is busy.
    pub(crate) fn open_crop_handle(&self) -> Rc<dyn Fn(MediaId)> {
        let inner = Rc::clone(&self.inner);
        Rc::new(move |id| run_or_defer(&inner, move |i| i.open_crop_for(id)))
    }

    /// The editor wrote crop areas back after an undo or redo: refresh
    /// what shows them. Deferred when the library is busy.
    pub(crate) fn fixes_restored_handle(&self) -> Rc<dyn Fn(Vec<MediaId>)> {
        let inner = Rc::clone(&self.inner);
        Rc::new(move |ids| {
            run_or_defer(&inner, move |i| {
                // A cleaned copy changed: the grid's cached pictures are stale.
                for id in &ids {
                    i.images.remove(id);
                }
                i.mark_dirty();
                i.refresh_inspector();
            });
        })
    }

    /// Replaces the file dialogs of the import buttons (tests).
    #[cfg(test)]
    pub(crate) fn set_picker(&self, picker: picker::Picker) {
        self.inner.borrow_mut().picker = picker;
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
                s.set_col_sharp(c.sharpness);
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
        self.sync_menu_flags();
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
        s.set_blurry_only(self.view.blurry_only);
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
                        sharpness: -1,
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

    /// Result messages (status kinds 3, 5, 6, 7) give way to the selection
    /// count after a while.
    fn expire_result(&mut self) {
        if self
            .result_since
            .is_some_and(|t| t.elapsed() >= RESULT_VISIBLE)
        {
            self.clear_result();
        }
    }

    pub(super) fn clear_result(&mut self) {
        self.result_since = None;
        if let Some(w) = self.state() {
            let s = w.global::<LibraryState>();
            if s.get_status_kind() >= 3 && s.get_status_kind() != 4 {
                s.set_status_kind(0);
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
        let updated: Vec<MediaId> = events
            .iter()
            .filter_map(|ev| match ev {
                LibraryEvent::ItemUpdated(id) => Some(*id),
                _ => None,
            })
            .collect();
        if !updated.is_empty()
            && let Some(hook) = self.library_updated.clone()
        {
            hook(updated);
        }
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
                        self.result_since = Some(Instant::now());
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
                    self.result_since = Some(Instant::now());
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
                    self.result_since = Some(Instant::now());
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
                        self.crop_preview_ready(id, &path);
                        self.retouch_preview_ready(id, &path);
                        if let Some(hook) = self.preview_ready.clone() {
                            hook(id, Some(path));
                        }
                    }
                },
                LibraryEvent::ThumbFailed { id, level, message } => {
                    debug!(%id, ?level, message, "thumbnail failed");
                    if level == ThumbLevel::Preview
                        && let Some(hook) = self.preview_ready.clone()
                    {
                        hook(id, None);
                    }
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
    // Only photos carry a score; videos and audio never show the badge.
    let (level, score) = library_view::sharpness_cell(if r.kind == MediaKind::Photo {
        r.sharpness
    } else {
        None
    });
    c.sharpness = level;
    c.sharpness_score = score;
    c.cleaned = r.kind == MediaKind::Photo && r.organise.cleaned.is_some();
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
        crop_set: r.organise.crop.is_some(),
        cleaned: r.organise.cleaned.is_some(),
        can_retouch: retouch::can_retouch(r),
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

#[cfg(test)]
mod updated_tests {
    use std::cell::RefCell;

    use super::*;
    use crate::test_support::env;

    /// A relink by re-import reaches the editor (#43).
    #[test]
    fn updated_items_are_passed_to_the_editor() {
        let e = env();
        let ids = e.import(&["photo_landscape.jpg"], None);
        let c = e.library_controller();
        let told = Rc::new(RefCell::new(Vec::new()));
        let t = Rc::clone(&told);
        c.connect_library_updated(Rc::new(move |ids| t.borrow_mut().extend(ids)));
        c.inner.borrow_mut().pump_events();
        told.borrow_mut().clear();
        let old = e.library.catalogue().get(ids[0]).unwrap().path;
        let new = e.dirs.data.join("moved.jpg");
        std::fs::rename(&old, &new).unwrap();
        e.library.import(vec![new]);
        e.run_jobs();
        c.inner.borrow_mut().pump_events();
        assert_eq!(*told.borrow(), ids);
    }
}
