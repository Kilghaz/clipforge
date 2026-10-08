//! Pure view logic for the library grid: layout maths, query state and the
//! window of rows whose thumbnails we keep in memory. No Slint here.

use std::collections::{HashSet, VecDeque};

use clipforge_core::MediaId;
use clipforge_library::{Folder, FolderId, FolderScope, Query, Sort, TagId};
use clipforge_media::MediaKind;

/// Width of one grid cell including its gap, in logical pixels. Must match
/// `CellView` (104 px) plus the row spacing (8 px) in `library.slint`.
pub(crate) const CELL_WIDTH: f32 = 112.0;
/// Visible width of a cell (without the gap).
pub(crate) const CELL_VISIBLE_WIDTH: f32 = 104.0;
/// Height of a grid row; must match the row height in `library.slint`.
pub(crate) const ROW_HEIGHT: f32 = 120.0;
/// Visible height of a cell.
pub(crate) const CELL_VISIBLE_HEIGHT: f32 = 112.0;
/// Left padding of the grid, in logical pixels.
pub(crate) const GRID_PADDING: f32 = 12.0;
/// Height of a list-view row; must match `library.slint`.
pub(crate) const LIST_ROW_HEIGHT: f32 = 56.0;
/// Pointer travel before a press turns into a drag.
pub(crate) const DRAG_THRESHOLD: f32 = 6.0;

/// Number of columns that fit into `width`. Never below one.
#[must_use]
pub(crate) fn columns_for_width(width: f32) -> usize {
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let n = ((width - 2.0 * GRID_PADDING) / CELL_WIDTH).floor().max(1.0) as usize;
    n
}

#[must_use]
pub(crate) fn row_count(items: usize, columns: usize) -> usize {
    items.div_ceil(columns.max(1))
}

#[must_use]
pub(crate) fn row_of(index: usize, columns: usize) -> usize {
    index / columns.max(1)
}

/// Filter entries as shown in the kind picker, in order.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum KindFilter {
    All,
    Photos,
    Videos,
    Audio,
}

impl KindFilter {
    pub(crate) const ALL: [KindFilter; 4] = [
        KindFilter::All,
        KindFilter::Photos,
        KindFilter::Videos,
        KindFilter::Audio,
    ];

    #[must_use]
    pub(crate) fn from_index(i: i32) -> KindFilter {
        usize::try_from(i)
            .ok()
            .and_then(|i| Self::ALL.get(i).copied())
            .unwrap_or(KindFilter::All)
    }

    fn kinds(self) -> Option<Vec<MediaKind>> {
        match self {
            KindFilter::All => None,
            KindFilter::Photos => Some(vec![MediaKind::Photo]),
            KindFilter::Videos => Some(vec![MediaKind::Video]),
            KindFilter::Audio => Some(vec![MediaKind::Audio]),
        }
    }
}

/// Sort entries as shown in the sort picker, in order.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum SortChoice {
    Date,
    Name,
    Kind,
    Added,
    Length,
    Size,
}

impl SortChoice {
    pub(crate) const ALL: [SortChoice; 6] = [
        SortChoice::Date,
        SortChoice::Name,
        SortChoice::Kind,
        SortChoice::Added,
        SortChoice::Length,
        SortChoice::Size,
    ];

    #[must_use]
    pub(crate) fn index(self) -> i32 {
        Self::ALL
            .iter()
            .position(|c| *c == self)
            .and_then(|i| i32::try_from(i).ok())
            .unwrap_or(0)
    }

    #[must_use]
    pub(crate) fn from_index(i: i32) -> SortChoice {
        usize::try_from(i)
            .ok()
            .and_then(|i| Self::ALL.get(i).copied())
            .unwrap_or(SortChoice::Date)
    }

    fn sort(self) -> Sort {
        match self {
            SortChoice::Date => Sort::CapturedAt,
            SortChoice::Name => Sort::Name,
            SortChoice::Kind => Sort::Kind,
            SortChoice::Added => Sort::AddedAt,
            SortChoice::Length => Sort::Duration,
            SortChoice::Size => Sort::FileSize,
        }
    }

    /// Dates, additions, lengths and sizes read best largest-first; names
    /// and types A to Z.
    #[must_use]
    pub(crate) fn default_descending(self) -> bool {
        !matches!(self, SortChoice::Name | SortChoice::Kind)
    }
}

/// What the toolbar currently says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ViewState {
    pub search: String,
    pub filter: KindFilter,
    pub sort: SortChoice,
    pub descending: bool,
    /// The open virtual folder (`None`: the top level).
    pub folder: Option<FolderId>,
    /// Tag filter: items must carry all of them.
    pub tags: Vec<TagId>,
    /// Hide items the open project uses.
    pub unused_only: bool,
}

/// The view "Show in library" switches to: no search or filters (so the
/// picture is not hidden), the picture's folder open; sort and order kept.
pub(crate) fn view_to_show(view: &ViewState, folder: Option<FolderId>) -> ViewState {
    ViewState {
        search: String::new(),
        filter: KindFilter::All,
        tags: Vec::new(),
        unused_only: false,
        folder,
        sort: view.sort,
        descending: view.descending,
    }
}

impl Default for ViewState {
    fn default() -> Self {
        ViewState {
            search: String::new(),
            filter: KindFilter::All,
            sort: SortChoice::Date,
            descending: true,
            folder: None,
            tags: Vec::new(),
            unused_only: false,
        }
    }
}

impl ViewState {
    /// Any search or filter is active: the view lists matching items from
    /// the open folder and all folders inside it, without folder tiles.
    #[must_use]
    pub(crate) fn searching(&self) -> bool {
        !self.search.trim().is_empty()
            || self.filter != KindFilter::All
            || !self.tags.is_empty()
            || self.unused_only
    }

    /// The catalogue query; `used` are the items of the open project
    /// (left out with "Unused only").
    #[must_use]
    pub(crate) fn query(&self, used: &HashSet<MediaId>) -> Query {
        let mut q = Query::all()
            .text(self.search.clone())
            .sort(self.sort.sort(), self.descending);
        q.kinds = self.filter.kinds();
        q.folder = if self.searching() {
            FolderScope::Within(self.folder)
        } else {
            FolderScope::In(self.folder)
        };
        q.tags_all.clone_from(&self.tags);
        if self.unused_only {
            q.exclude = used.iter().copied().collect();
            q.exclude.sort();
        }
        q
    }
}

/// The breadcrumb from the top level to `current`: `None` is the library
/// itself. A folder that no longer exists ends the path.
#[must_use]
pub(crate) fn crumbs(
    folders: &[Folder],
    current: Option<FolderId>,
) -> Vec<(Option<FolderId>, String)> {
    let mut path = Vec::new();
    let mut cur = current;
    while let Some(id) = cur {
        let Some(f) = folders.iter().find(|f| f.id == id) else {
            break;
        };
        if path.iter().any(|(p, _)| *p == Some(id)) {
            break;
        }
        path.push((Some(id), f.name.clone()));
        cur = f.parent;
    }
    path.push((None, String::new()));
    path.reverse();
    path
}

/// Folders directly inside `parent`, by name.
#[must_use]
pub(crate) fn child_folders(folders: &[Folder], parent: Option<FolderId>) -> Vec<Folder> {
    let mut out: Vec<Folder> = folders
        .iter()
        .filter(|f| f.parent == parent)
        .cloned()
        .collect();
    out.sort_by_key(|f| f.name.to_lowercase());
    out
}

/// Every folder in tree order with its depth (for "Move to folder").
#[must_use]
pub(crate) fn folder_tree(folders: &[Folder]) -> Vec<(FolderId, usize, String)> {
    fn walk(
        folders: &[Folder],
        parent: Option<FolderId>,
        depth: usize,
        out: &mut Vec<(FolderId, usize, String)>,
    ) {
        for f in child_folders(folders, parent) {
            if out.iter().any(|(id, _, _)| *id == f.id) {
                continue;
            }
            out.push((f.id, depth, f.name.clone()));
            walk(folders, Some(f.id), depth + 1, out);
        }
    }
    let mut out = Vec::new();
    walk(folders, None, 0, &mut out);
    out
}

/// "Trips / Italy" for an item's folder (empty at the top level).
#[must_use]
pub(crate) fn folder_path(folders: &[Folder], id: Option<FolderId>) -> String {
    crumbs(folders, id)
        .into_iter()
        .skip(1)
        .map(|(_, n)| n)
        .collect::<Vec<_>>()
        .join(" / ")
}

/// How a tag sits on the selection: 0 none, 1 some, 2 all.
#[must_use]
pub(crate) fn tag_state(selected: &[&[TagId]], tag: TagId) -> u8 {
    let with = selected.iter().filter(|t| t.contains(&tag)).count();
    match with {
        0 => 0,
        n if n == selected.len() => 2,
        _ => 1,
    }
}

/// Which optional list columns fit (Name is always shown).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) struct ListColumns {
    pub date: bool,
    pub kind: bool,
    pub length: bool,
    pub tags: bool,
    pub size: bool,
}

/// Columns drop from the right as the panel narrows (Size first).
#[must_use]
pub(crate) fn list_columns(width: f32) -> ListColumns {
    ListColumns {
        date: width >= 300.0,
        kind: width >= 400.0,
        length: width >= 460.0,
        tags: width >= 540.0,
        size: width >= 620.0,
    }
}

/// A click on a list column header: that column sorts; clicking the
/// sorting column again reverses it.
#[must_use]
pub(crate) fn header_sort(
    current: SortChoice,
    descending: bool,
    clicked: SortChoice,
) -> (SortChoice, bool) {
    if current == clicked {
        (clicked, !descending)
    } else {
        (clicked, clicked.default_descending())
    }
}

/// List rows (one item per row) touched by a vertical marquee band.
#[must_use]
pub(crate) fn rows_in_band(items: usize, a: f32, b: f32) -> Vec<usize> {
    let (y0, y1) = (a.min(b).max(0.0), a.max(b));
    if items == 0 || y1 < 0.0 {
        return Vec::new();
    }
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let (first, last) = (
        (y0 / LIST_ROW_HEIGHT).floor() as usize,
        (y1 / LIST_ROW_HEIGHT).floor() as usize,
    );
    (first..=last.min(items - 1)).collect()
}

/// Cell rectangle in grid coordinates (origin at the top-left of row 0).
#[must_use]
pub(crate) fn cell_rect(index: usize, columns: usize) -> (f32, f32, f32, f32) {
    let columns = columns.max(1);
    let row = index / columns;
    let col = index % columns;
    #[allow(clippy::cast_precision_loss)]
    (
        GRID_PADDING + col as f32 * CELL_WIDTH,
        row as f32 * ROW_HEIGHT,
        CELL_VISIBLE_WIDTH,
        CELL_VISIBLE_HEIGHT,
    )
}

/// Indices of the cells intersecting the rectangle spanned by two corners
/// (grid coordinates, any order), in index order.
#[must_use]
pub(crate) fn cells_in_rect(
    items: usize,
    columns: usize,
    a: (f32, f32),
    b: (f32, f32),
) -> Vec<usize> {
    let columns = columns.max(1);
    let (x0, x1) = (a.0.min(b.0), a.0.max(b.0));
    let (y0, y1) = (a.1.min(b.1), a.1.max(b.1));
    if items == 0 || x1 < 0.0 || y1 < 0.0 {
        return Vec::new();
    }
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let first_row = (y0.max(0.0) / ROW_HEIGHT).floor() as usize;
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let last_row = (y1.max(0.0) / ROW_HEIGHT).floor() as usize;
    let mut out = Vec::new();
    for row in first_row..=last_row.min(row_count(items, columns).saturating_sub(1)) {
        #[allow(clippy::cast_precision_loss)]
        let row_top = row as f32 * ROW_HEIGHT;
        if y0 > row_top + CELL_VISIBLE_HEIGHT || y1 < row_top {
            continue;
        }
        for col in 0..columns {
            let index = row * columns + col;
            if index >= items {
                break;
            }
            let (cx, _, cw, _) = cell_rect(index, columns);
            if x1 >= cx && x0 <= cx + cw {
                out.push(index);
            }
        }
    }
    out
}

/// A keyboard move inside the grid (Fluent GridView inner navigation).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum GridNav {
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    PageUp,
    PageDown,
}

/// Where focus lands after `nav` from `from` in a grid of `len` items laid
/// out in `columns`, with `page_rows` fully visible rows. `None` for an
/// empty grid. A stale `from` is clamped first; moving down from the last
/// row stays put, and down into a shorter last row lands on the last item.
#[must_use]
pub(crate) fn grid_nav(
    from: usize,
    len: usize,
    columns: usize,
    page_rows: usize,
    nav: GridNav,
) -> Option<usize> {
    let last = len.checked_sub(1)?;
    let cols = columns.max(1);
    let from = from.min(last);
    let down = |rows: usize| {
        if row_of(from, cols) == row_of(last, cols) {
            from
        } else {
            (from + rows * cols).min(last)
        }
    };
    let up = |rows: usize| from.checked_sub(rows * cols).unwrap_or(from % cols);
    let page = page_rows.max(1);
    Some(match nav {
        GridNav::Left => from.saturating_sub(1),
        GridNav::Right => (from + 1).min(last),
        GridNav::Up => up(1),
        GridNav::Down => down(1),
        GridNav::Home => 0,
        GridNav::End => last,
        GridNav::PageUp => up(page),
        GridNav::PageDown => down(page),
    })
}

/// How a keyboard move affects the selection (Fluent extended selection).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum KeyMode {
    /// Plain arrow: selection follows focus.
    Replace,
    /// Shift: range from the anchor to the new focus.
    Extend,
    /// Ctrl/Cmd: focus moves, selection stays.
    FocusOnly,
}

/// Multi-selection over the ordered grid items.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct GridSelection {
    pub ids: std::collections::HashSet<clipforge_core::MediaId>,
    /// Anchor for shift-range selection, as an index into the current order.
    pub anchor: Option<usize>,
    /// Keyboard focus, as an index into the current order. Clicks move it
    /// too, so the keyboard continues from where the mouse was.
    pub focus: Option<usize>,
}

impl GridSelection {
    /// Click semantics: plain replaces, shift extends from the anchor,
    /// toggle (Cmd/Ctrl) flips one item.
    pub(crate) fn click(
        &mut self,
        ids: &[clipforge_core::MediaId],
        index: usize,
        shift: bool,
        toggle: bool,
    ) {
        let Some(&clicked) = ids.get(index) else {
            return;
        };
        self.focus = Some(index);
        if shift {
            let anchor = self.anchor.unwrap_or(index).min(ids.len() - 1);
            let (lo, hi) = if anchor <= index {
                (anchor, index)
            } else {
                (index, anchor)
            };
            if !toggle {
                self.ids.clear();
            }
            self.ids.extend(ids[lo..=hi].iter().copied());
        } else if toggle {
            if !self.ids.remove(&clicked) {
                self.ids.insert(clicked);
            }
            self.anchor = Some(index);
        } else {
            self.ids.clear();
            self.ids.insert(clicked);
            self.anchor = Some(index);
        }
    }

    /// Marquee result: replaces the selection, or adds to `base` when
    /// `additive` (shift/Cmd held when the drag started).
    pub(crate) fn marquee(
        &mut self,
        ids: &[clipforge_core::MediaId],
        hits: &[usize],
        base: &std::collections::HashSet<clipforge_core::MediaId>,
        additive: bool,
    ) {
        self.ids = if additive {
            base.clone()
        } else {
            std::collections::HashSet::new()
        };
        self.ids
            .extend(hits.iter().filter_map(|i| ids.get(*i).copied()));
    }

    /// Selected ids in grid order.
    #[must_use]
    pub(crate) fn ordered(&self, ids: &[clipforge_core::MediaId]) -> Vec<clipforge_core::MediaId> {
        ids.iter()
            .copied()
            .filter(|id| self.ids.contains(id))
            .collect()
    }

    /// Moves focus to `index` and updates the selection per `mode`.
    pub(crate) fn key_select(
        &mut self,
        ids: &[clipforge_core::MediaId],
        index: usize,
        mode: KeyMode,
    ) {
        if index >= ids.len() {
            return;
        }
        match mode {
            KeyMode::Replace => self.click(ids, index, false, false),
            KeyMode::Extend => self.click(ids, index, true, false),
            KeyMode::FocusOnly => self.focus = Some(index),
        }
    }

    /// Space: flips the focused item in or out of the selection.
    pub(crate) fn toggle_focused(&mut self, ids: &[clipforge_core::MediaId]) {
        if let Some(f) = self.focus {
            self.click(ids, f, false, true);
        }
    }

    /// Where focus goes when the grid is entered with Tab: the last focused
    /// item, else the first selected one, else the first item.
    #[must_use]
    pub(crate) fn entry_focus(&self, ids: &[clipforge_core::MediaId]) -> Option<usize> {
        if ids.is_empty() {
            return None;
        }
        self.focus
            .filter(|f| *f < ids.len())
            .or_else(|| ids.iter().position(|id| self.ids.contains(id)))
            .or(Some(0))
    }

    pub(crate) fn retain_existing(&mut self, ids: &[clipforge_core::MediaId]) {
        let existing: std::collections::HashSet<_> = ids.iter().copied().collect();
        self.ids.retain(|id| existing.contains(id));
        if self.anchor.is_some_and(|a| a >= ids.len()) {
            self.anchor = None;
        }
        self.focus = match ids.len().checked_sub(1) {
            None => None,
            Some(last) => self.focus.map(|f| f.min(last)),
        };
    }

    pub(crate) fn clear(&mut self) {
        self.ids.clear();
        self.anchor = None;
    }
}

/// Remembers which grid cells were shown recently so thumbnails for cells
/// far away can be dropped from memory.
#[derive(Debug, Default)]
pub(crate) struct ThumbWindow {
    order: VecDeque<usize>,
    capacity: usize,
}

impl ThumbWindow {
    #[must_use]
    pub(crate) fn new(capacity: usize) -> Self {
        ThumbWindow {
            order: VecDeque::new(),
            capacity: capacity.max(1),
        }
    }

    /// Records that `index` is visible. Returns indices whose images should
    /// be released now.
    pub(crate) fn shown(&mut self, index: usize) -> Vec<usize> {
        if let Some(pos) = self.order.iter().position(|i| *i == index) {
            self.order.remove(pos);
        }
        self.order.push_back(index);
        let mut evicted = Vec::new();
        while self.order.len() > self.capacity {
            if let Some(old) = self.order.pop_front() {
                evicted.push(old);
            }
        }
        evicted
    }

    pub(crate) fn clear(&mut self) {
        self.order.clear();
    }

    #[must_use]
    pub(crate) fn contains(&self, index: usize) -> bool {
        self.order.contains(&index)
    }
}

// ----- focus point dialog (docs/ux/decisions/collage-focus.md) ------------

use clipforge_core::Focus;
use clipforge_core::focus::FOCUS_ONE;
use clipforge_core::project::Quarter;

fn unit(v: f64) -> u16 {
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let u = (v * f64::from(FOCUS_ONE))
        .round()
        .clamp(0.0, f64::from(u16::MAX)) as u16;
    u
}

fn frac(u: u16) -> f64 {
    f64::from(u) / f64::from(FOCUS_ONE)
}

/// The focus as the dialog shows it: on the photo turned by the library
/// fix `turn`; a new one is a default circle in the middle.
#[must_use]
pub(crate) fn focus_shown(stored: Option<Focus>, turn: Quarter) -> Focus {
    stored.map_or_else(
        || Focus::at(FOCUS_ONE / 2, FOCUS_ONE / 2),
        |f| f.rotated(turn),
    )
}

/// The shown focus back in the file's own orientation, for the library.
#[must_use]
pub(crate) fn focus_stored(shown: Focus, turn: Quarter) -> Focus {
    shown.rotated(turn.inverse()).clamped()
}

/// A pointer on the canvas at (`fx`, `fy`), fractions of a photo of
/// `aspect` (w / h): `kind` 0 moves the centre there, 1 sets the width so
/// the right edge of the ellipse is under the pointer, 2 the height.
#[must_use]
pub(crate) fn focus_pointer(f: Focus, kind: i32, fx: f64, fy: f64, aspect: f64) -> Focus {
    let aspect = aspect.max(0.01);
    let short = aspect.min(1.0);
    let (fx, fy) = (fx.clamp(0.0, 1.0), fy.clamp(0.0, 1.0));
    match kind {
        0 => Focus {
            x: unit(fx),
            y: unit(fy),
            ..f
        },
        // Distances in units of the photo height, over the shorter side.
        1 => Focus {
            rx: unit((fx - frac(f.x)).abs() * aspect / short),
            ..f
        },
        2 => Focus {
            ry: unit((fy - frac(f.y)).abs() / short),
            ..f
        },
        _ => f,
    }
    .clamped()
}

/// Arrow keys: the centre moves by (`dx`, `dy`) fractions of the photo.
#[must_use]
pub(crate) fn focus_nudge(f: Focus, dx: f64, dy: f64) -> Focus {
    Focus {
        x: unit((frac(f.x) + dx).clamp(0.0, 1.0)),
        y: unit((frac(f.y) + dy).clamp(0.0, 1.0)),
        ..f
    }
    .clamped()
}

/// The sliders: radii in percent of the shorter side.
#[must_use]
pub(crate) fn focus_sizes(f: Focus, rx_percent: f64, ry_percent: f64) -> Focus {
    Focus {
        rx: unit(rx_percent / 100.0),
        ry: unit(ry_percent / 100.0),
        ..f
    }
    .clamped()
}

/// What the canvas draws: centre and the ellipse's width and height as
/// fractions of the photo's width and height.
#[must_use]
pub(crate) fn focus_view(f: Focus, aspect: f64) -> (f64, f64, f64, f64) {
    let aspect = aspect.max(0.01);
    let short = aspect.min(1.0);
    (
        frac(f.x),
        frac(f.y),
        2.0 * frac(f.rx) * short / aspect,
        2.0 * frac(f.ry) * short,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn showing_a_picture_clears_search_and_filters_and_opens_its_folder() {
        let view = ViewState {
            search: "beach".into(),
            filter: KindFilter::Videos,
            sort: SortChoice::Name,
            descending: false,
            folder: Some(FolderId(1)),
            tags: vec![TagId(3)],
            unused_only: true,
        };
        let shown = view_to_show(&view, Some(FolderId(7)));
        assert_eq!(
            shown,
            ViewState {
                search: String::new(),
                filter: KindFilter::All,
                sort: SortChoice::Name,
                descending: false,
                folder: Some(FolderId(7)),
                tags: Vec::new(),
                unused_only: false,
            }
        );
    }

    #[test]
    fn showing_a_picture_at_the_top_level_opens_no_folder() {
        let view = ViewState {
            folder: Some(FolderId(1)),
            ..ViewState::default()
        };
        assert_eq!(view_to_show(&view, None).folder, None);
    }

    #[test]
    fn columns_never_below_one_and_grow_with_width() {
        assert_eq!(columns_for_width(0.0), 1);
        assert_eq!(columns_for_width(200.0), 1);
        assert_eq!(columns_for_width(2.0 * GRID_PADDING + 3.0 * CELL_WIDTH), 3);
        assert_eq!(
            columns_for_width(2.0 * GRID_PADDING + 3.0 * CELL_WIDTH - 1.0),
            2
        );
    }

    #[test]
    fn rows_and_positions() {
        assert_eq!(row_count(0, 4), 0);
        assert_eq!(row_count(1, 4), 1);
        assert_eq!(row_count(4, 4), 1);
        assert_eq!(row_count(5, 4), 2);
        assert_eq!(row_count(5, 0), 5, "zero columns behaves like one");
        assert_eq!(row_of(7, 4), 1);
        assert_eq!(row_of(8, 4), 2);
    }

    #[test]
    fn view_state_builds_expected_query() {
        let q = ViewState::default().query(&HashSet::new());
        assert_eq!(q.kinds, None);
        assert_eq!(q.text, None);
        assert_eq!(q.sort, Sort::CapturedAt);
        assert!(q.descending);

        let q = ViewState {
            search: " beach ".into(),
            filter: KindFilter::from_index(2),
            sort: SortChoice::from_index(1),
            descending: SortChoice::from_index(1).default_descending(),
            ..ViewState::default()
        }
        .query(&HashSet::new());
        assert_eq!(q.kinds, Some(vec![MediaKind::Video]));
        assert_eq!(q.text.as_deref(), Some(" beach "));
        assert_eq!(q.sort, Sort::Name);
        assert!(!q.descending);
        assert_eq!(KindFilter::from_index(99), KindFilter::All);
        assert_eq!(SortChoice::from_index(-1), SortChoice::Date);
    }

    #[test]
    fn cell_rects_and_marquee_hits() {
        let (x, y, w, h) = cell_rect(5, 3);
        assert_eq!(
            (x, y, w, h),
            (
                GRID_PADDING + 2.0 * CELL_WIDTH,
                ROW_HEIGHT,
                CELL_VISIBLE_WIDTH,
                CELL_VISIBLE_HEIGHT
            )
        );
        // A rectangle covering the middle of row 0 and row 1 in a 3-column grid of 7 items.
        let hits = cells_in_rect(
            7,
            3,
            (GRID_PADDING + CELL_WIDTH + 10.0, 10.0),
            (GRID_PADDING + 2.0 * CELL_WIDTH + 10.0, ROW_HEIGHT + 10.0),
        );
        assert_eq!(hits, [1, 2, 4, 5]);
        // Corners given in the other order give the same result.
        let same = cells_in_rect(
            7,
            3,
            (GRID_PADDING + 2.0 * CELL_WIDTH + 10.0, ROW_HEIGHT + 10.0),
            (GRID_PADDING + CELL_WIDTH + 10.0, 10.0),
        );
        assert_eq!(same, hits);
        // A rectangle in the gap between cells hits nothing.
        assert!(
            cells_in_rect(
                7,
                3,
                (GRID_PADDING + CELL_VISIBLE_WIDTH + 1.0, 5.0),
                (GRID_PADDING + CELL_WIDTH - 1.0, 6.0)
            )
            .is_empty()
        );
        // Beyond the last row is clamped; last partial row respected.
        assert_eq!(
            cells_in_rect(7, 3, (0.0, 2.0 * ROW_HEIGHT), (10_000.0, 10_000.0)),
            [6]
        );
        assert!(cells_in_rect(0, 3, (0.0, 0.0), (100.0, 100.0)).is_empty());
        assert!(cells_in_rect(7, 3, (-50.0, -50.0), (-1.0, -1.0)).is_empty());
    }

    #[test]
    fn grid_selection_semantics() {
        use clipforge_core::MediaId;
        let ids: Vec<MediaId> = (0..6).map(|_| MediaId::new()).collect();
        let mut s = GridSelection::default();
        s.click(&ids, 1, false, false);
        assert_eq!(s.ordered(&ids), [ids[1]]);
        s.click(&ids, 4, true, false);
        assert_eq!(s.ordered(&ids), ids[1..=4]);
        s.click(&ids, 0, false, true);
        assert_eq!(s.ordered(&ids).len(), 5);
        s.click(&ids, 2, false, true);
        assert!(!s.ids.contains(&ids[2]));
        s.click(&ids, 5, true, true);
        assert!(
            s.ids.contains(&ids[3]) && s.ids.contains(&ids[5]),
            "shift+toggle adds a range"
        );
        let base = s.ids.clone();
        s.marquee(&ids, &[0, 1], &base, false);
        assert_eq!(s.ordered(&ids), ids[0..=1]);
        s.marquee(&ids, &[5], &base, true);
        assert!(s.ids.contains(&ids[5]) && s.ids.contains(&ids[0]));
        s.retain_existing(&ids[..2]);
        assert_eq!(s.ordered(&ids), [ids[0], ids[1]]);
        s.click(&ids, 99, false, false);
        s.clear();
        assert!(s.ids.is_empty());
    }

    #[test]
    fn thumb_window_evicts_least_recently_shown() {
        let mut w = ThumbWindow::new(3);
        assert!(w.shown(1).is_empty());
        assert!(w.shown(2).is_empty());
        assert!(w.shown(3).is_empty());
        assert_eq!(
            w.shown(1),
            Vec::<usize>::new(),
            "re-showing moves to the back"
        );
        assert_eq!(w.shown(4), vec![2]);
        assert_eq!(w.shown(5), vec![3]);
        assert!(w.contains(1) && w.contains(4) && w.contains(5));
        w.clear();
        assert!(!w.contains(1));
    }

    #[test]
    fn grid_nav_moves_in_reading_order_and_clamps() {
        // 10 items in 4 columns: rows [0..4), [4..8), [8..10).
        let nav = |from, n| grid_nav(from, 10, 4, 2, n);
        assert_eq!(nav(0, GridNav::Left), Some(0), "clamps at the start");
        assert_eq!(nav(3, GridNav::Right), Some(4), "wraps to the next row");
        assert_eq!(nav(4, GridNav::Left), Some(3), "wraps to the previous row");
        assert_eq!(nav(9, GridNav::Right), Some(9), "clamps at the end");
        assert_eq!(nav(5, GridNav::Up), Some(1));
        assert_eq!(nav(1, GridNav::Up), Some(1), "top row stays");
        assert_eq!(nav(1, GridNav::Down), Some(5));
        assert_eq!(nav(6, GridNav::Home), Some(0));
        assert_eq!(nav(2, GridNav::End), Some(9));
        assert_eq!(grid_nav(0, 0, 4, 2, GridNav::Right), None, "empty grid");
    }

    #[test]
    fn grid_nav_down_into_short_last_row_lands_on_last_item() {
        // Column 3 of row 1 (index 7) has no cell below it in the last row.
        assert_eq!(grid_nav(7, 10, 4, 2, GridNav::Down), Some(9));
        assert_eq!(
            grid_nav(9, 10, 4, 2, GridNav::Down),
            Some(9),
            "last row stays"
        );
        assert_eq!(
            grid_nav(20, 10, 4, 2, GridNav::Left),
            Some(8),
            "stale index clamps, then moves"
        );
    }

    #[test]
    fn grid_nav_page_moves_by_visible_rows() {
        // 40 items, 4 columns, 3 visible rows.
        assert_eq!(grid_nav(1, 40, 4, 3, GridNav::PageDown), Some(13));
        assert_eq!(grid_nav(13, 40, 4, 3, GridNav::PageUp), Some(1));
        assert_eq!(
            grid_nav(5, 40, 4, 3, GridNav::PageUp),
            Some(1),
            "clamps to the top row"
        );
        assert_eq!(
            grid_nav(38, 40, 4, 3, GridNav::PageDown),
            Some(38),
            "last row stays"
        );
        assert_eq!(
            grid_nav(30, 40, 4, 3, GridNav::PageDown),
            Some(39),
            "short of a full page lands on the last item's row"
        );
        assert_eq!(
            grid_nav(1, 40, 4, 0, GridNav::PageDown),
            Some(5),
            "at least one row"
        );
    }

    fn media_ids(n: usize) -> Vec<clipforge_core::MediaId> {
        (0..n).map(|_| clipforge_core::MediaId::new()).collect()
    }

    #[test]
    fn keyboard_select_plain_replaces_and_sets_anchor() {
        let ids = media_ids(6);
        let mut sel = GridSelection::default();
        sel.key_select(&ids, 2, KeyMode::Replace);
        sel.key_select(&ids, 3, KeyMode::Replace);
        assert_eq!(sel.ordered(&ids), vec![ids[3]]);
        assert_eq!(sel.anchor, Some(3));
        assert_eq!(sel.focus, Some(3));
    }

    #[test]
    fn keyboard_select_shift_extends_from_anchor() {
        let ids = media_ids(6);
        let mut sel = GridSelection::default();
        sel.key_select(&ids, 1, KeyMode::Replace);
        sel.key_select(&ids, 2, KeyMode::Extend);
        sel.key_select(&ids, 4, KeyMode::Extend);
        assert_eq!(sel.ordered(&ids), ids[1..=4].to_vec());
        assert_eq!(sel.anchor, Some(1), "anchor stays while extending");
        sel.key_select(&ids, 0, KeyMode::Extend);
        assert_eq!(
            sel.ordered(&ids),
            ids[0..=1].to_vec(),
            "range flips around the anchor"
        );
    }

    #[test]
    fn keyboard_focus_only_leaves_the_selection() {
        let ids = media_ids(6);
        let mut sel = GridSelection::default();
        sel.key_select(&ids, 1, KeyMode::Replace);
        sel.key_select(&ids, 4, KeyMode::FocusOnly);
        assert_eq!(sel.ordered(&ids), vec![ids[1]]);
        assert_eq!(sel.focus, Some(4));
        assert_eq!(sel.anchor, Some(1));
    }

    #[test]
    fn keyboard_toggle_flips_one_and_moves_anchor() {
        let ids = media_ids(6);
        let mut sel = GridSelection::default();
        sel.key_select(&ids, 1, KeyMode::Replace);
        sel.key_select(&ids, 3, KeyMode::FocusOnly);
        sel.toggle_focused(&ids);
        assert_eq!(sel.ordered(&ids), vec![ids[1], ids[3]]);
        assert_eq!(sel.anchor, Some(3));
        sel.toggle_focused(&ids);
        assert_eq!(sel.ordered(&ids), vec![ids[1]]);
    }

    #[test]
    fn entry_focus_prefers_last_focus_then_selection_then_first() {
        let ids = media_ids(6);
        let mut sel = GridSelection::default();
        assert_eq!(sel.entry_focus(&ids), Some(0));
        sel.click(&ids, 4, false, false);
        sel.focus = None;
        assert_eq!(sel.entry_focus(&ids), Some(4));
        sel.focus = Some(2);
        assert_eq!(sel.entry_focus(&ids), Some(2));
        assert_eq!(GridSelection::default().entry_focus(&[]), None);
    }

    #[test]
    fn clicks_move_focus_and_refresh_clamps_it() {
        let ids = media_ids(6);
        let mut sel = GridSelection::default();
        sel.click(&ids, 5, false, false);
        assert_eq!(sel.focus, Some(5));
        sel.retain_existing(&ids[..3]);
        assert_eq!(sel.focus, Some(2));
        sel.retain_existing(&[]);
        assert_eq!(sel.focus, None);
    }

    fn folder(id: i64, parent: Option<i64>, name: &str) -> Folder {
        Folder {
            id: FolderId(id),
            parent: parent.map(FolderId),
            name: name.into(),
        }
    }

    #[test]
    fn folders_give_crumbs_children_tree_and_paths() {
        let fs = vec![
            folder(1, None, "Trips"),
            folder(2, Some(1), "Italy"),
            folder(3, None, "birthdays"),
            folder(4, Some(1), "Alps"),
        ];
        let c = crumbs(&fs, Some(FolderId(2)));
        assert_eq!(
            c,
            vec![
                (None, String::new()),
                (Some(FolderId(1)), "Trips".into()),
                (Some(FolderId(2)), "Italy".into())
            ]
        );
        assert_eq!(crumbs(&fs, Some(FolderId(99))), vec![(None, String::new())]);
        let top: Vec<String> = child_folders(&fs, None)
            .into_iter()
            .map(|f| f.name)
            .collect();
        assert_eq!(top, ["birthdays", "Trips"], "by name, ignoring case");
        let tree: Vec<(i64, usize)> = folder_tree(&fs)
            .iter()
            .map(|(id, d, _)| (id.0, *d))
            .collect();
        assert_eq!(tree, [(3, 0), (1, 0), (4, 1), (2, 1)]);
        assert_eq!(folder_path(&fs, Some(FolderId(2))), "Trips / Italy");
        assert_eq!(folder_path(&fs, None), "");
    }

    #[test]
    fn searching_looks_through_subfolders_and_leaves_out_used_items() {
        let used: HashSet<MediaId> = [MediaId::new()].into_iter().collect();
        let mut v = ViewState {
            folder: Some(FolderId(7)),
            ..ViewState::default()
        };
        assert!(!v.searching());
        assert_eq!(v.query(&used).folder, FolderScope::In(Some(FolderId(7))));
        assert!(v.query(&used).exclude.is_empty());
        v.unused_only = true;
        assert!(v.searching());
        let q = v.query(&used);
        assert_eq!(q.folder, FolderScope::Within(Some(FolderId(7))));
        assert_eq!(q.exclude.len(), 1);
        v.unused_only = false;
        v.tags = vec![TagId(3)];
        assert_eq!(v.query(&used).tags_all, vec![TagId(3)]);
    }

    #[test]
    fn tag_states_list_columns_and_header_sorting() {
        let (a, b) = (TagId(1), TagId(2));
        let one: &[TagId] = &[a];
        let both: &[TagId] = &[a, b];
        assert_eq!(tag_state(&[one, both], a), 2);
        assert_eq!(tag_state(&[one, both], b), 1);
        assert_eq!(tag_state(&[one], b), 0);
        let narrow = list_columns(320.0);
        assert!(narrow.date && !narrow.kind && !narrow.size);
        let wide = list_columns(700.0);
        assert!(wide.kind && wide.length && wide.tags && wide.size);
        assert_eq!(
            header_sort(SortChoice::Date, true, SortChoice::Date),
            (SortChoice::Date, false)
        );
        assert_eq!(
            header_sort(SortChoice::Date, true, SortChoice::Name),
            (SortChoice::Name, false)
        );
        assert_eq!(
            header_sort(SortChoice::Name, false, SortChoice::Size),
            (SortChoice::Size, true)
        );
        assert_eq!(SortChoice::Size.index(), 5);
        assert_eq!(rows_in_band(10, 10.0, 130.0), vec![0, 1, 2]);
        assert_eq!(rows_in_band(2, 0.0, 1000.0), vec![0, 1]);
    }

    #[test]
    fn focus_edits_map_pointer_positions_through_the_rotation() {
        // A 4:3 photo turned a quarter in the library: shown 3:4.
        let stored = Focus {
            x: 2_000,
            y: 3_000,
            rx: 1_000,
            ry: 2_000,
        };
        let shown = focus_shown(Some(stored), Quarter::Cw90);
        assert_eq!((shown.x, shown.y), (7_000, 2_000));
        assert_eq!(focus_stored(shown, Quarter::Cw90), stored, "round trip");
        let fresh = focus_shown(None, Quarter::Cw270);
        assert_eq!(
            (fresh.x, fresh.y, fresh.rx),
            (5_000, 5_000, Focus::DEFAULT_RADIUS)
        );
        // Dragging on the canvas of the shown 3:4 photo.
        let aspect = 3.0 / 4.0;
        let moved = focus_pointer(shown, 0, 0.25, 0.8, aspect);
        assert_eq!((moved.x, moved.y), (2_500, 8_000));
        // The width handle 0.3 of the width right of the centre: the
        // shorter side is the width, so rx is 30 % of it.
        let wider = focus_pointer(moved, 1, 0.55, 0.1, aspect);
        assert_eq!(wider.rx, 3_000);
        // The height handle 0.2 of the height below: 0.2 × 4/3 short sides.
        let taller = focus_pointer(wider, 2, 0.9, 1.0, aspect);
        assert_eq!(taller.ry, 2_667);
        // The view reports the ellipse as fractions of width and height.
        let (x, y, w, h) = focus_view(taller, aspect);
        assert!((x - 0.25).abs() < 1e-9 && (y - 0.8).abs() < 1e-9);
        assert!((w - 0.6).abs() < 1e-3, "{w}");
        assert!((h - 0.4).abs() < 1e-3, "{h}");
        // Out of the photo and tiny sizes are clamped.
        let clamped = focus_pointer(taller, 0, -1.0, 9.0, aspect);
        assert_eq!((clamped.x, clamped.y), (0, FOCUS_ONE));
        assert_eq!(
            focus_pointer(clamped, 1, 0.0, 0.0, aspect).rx,
            Focus::MIN_RADIUS
        );
        let nudged = focus_nudge(Focus::at(5_000, 5_000), 0.01, -0.1);
        assert_eq!((nudged.x, nudged.y), (5_100, 4_000));
        let sized = focus_sizes(nudged, 40.0, 1.0);
        assert_eq!((sized.rx, sized.ry), (4_000, Focus::MIN_RADIUS));
    }
}
