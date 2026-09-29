# FolderView and CrumbBar (spec card)

Status: draft 2026-09-29
Implementation: `crates/app/ui/library.slint` → `FolderView`, `CrumbBar`;
view model `library_view::{crumbs, child_folders, folder_tree}`, controller
`library_ui::{open_folder, new_folder, rename_folder, delete_folder,
move_selection_to}`
Gallery rows: "Library organisation…" (tile), "Library list rows…" (row);
scene `library-list`, `library-folders` (breadcrumb)

## References (read, not remembered)

| Source | Page | Owns |
|---|---|---|
| Fluent 2 / Windows | https://learn.microsoft.com/en-us/windows/apps/design/controls/breadcrumbbar | path navigation, last item is the current location and not a link |
| Fluent 2 / Windows | https://learn.microsoft.com/en-us/windows/apps/design/controls/listview-and-gridview | folder items in grid / list, Enter opens |
| NN/G | https://www.nngroup.com/articles/breadcrumbs/ | breadcrumbs show hierarchy, every ancestor clickable |
| NN/G | https://www.nngroup.com/articles/drag-drop/ | highlight the drop target while hovering |

## Anatomy

| Element | Reference says | Ours | Status | Evidence |
|---|---|---|---|---|
| folder icon | Fluent: folder glyph | `Icons.folder` 40 px (tile) / 20 px (row) | ✅ | gallery |
| name | Fluent: below (grid) / beside (list) | caption, elided | ✅ | gallery |
| item count | optional | "124 items" (subfolders included) | ✅ | gallery |
| inline rename | Fluent: edit in place, Enter commits, Esc cancels | `LineEdit` in the tile | ✅ | F2, context menu |
| breadcrumb root | Fluent: first item is the root | "Library" | ✅ | scene `library-folders` |
| breadcrumb separators | Fluent: chevron | `chevron-right` 12 px | ✅ | |
| current location | Fluent: last item not interactive, emphasised | semibold, no hover, no click | ✅ | |

## States

| State | Reference says | Ours | Status | Evidence |
|---|---|---|---|---|
| default | | transparent | ✅ | gallery |
| hover | Fluent: subtle fill | `hover-tint` | ✅ | manual |
| focus (keyboard) | Fluent focus visual | selection tint + 2 px selection border while focused | ✅ | manual |
| drop target | NN/G: highlight | `drop-target` fill + 2 px accent border | ✅ | manual-checks |
| renaming | Fluent: text field | `LineEdit`, selected text | ✅ | manual |

## Metrics

| Property | Reference | Ours | Status |
|---|---|---|---|
| tile size | same as media cells | 104 × 112 | ✅ |
| row height | same as list rows | 52 px in a 56 px row | ✅ |
| breadcrumb height | control height | 32 px bar | ✅ |

## Behaviour and keyboard

| Behaviour | Reference | Ours | Status | Evidence |
|---|---|---|---|---|
| open | double-click, Enter | `open-folder`; default accessible action | ✅ | `a_folder_opens_on_double_click_and_items_ask_for_their_menu` |
| up one level | Backspace / Alt+↑ (Explorer) | grid key handler | ✅ | keyboard.md |
| rename / delete | F2 / Delete | contents move to the parent, no confirmation (nothing is lost) | ✅ | `folders_nest_scope_queries_and_delete_moves_contents_up` |
| move items | drag onto tile or crumb, or context menu | `drop-folder` set by the hovered target, read on release | ✅ | manual-checks |
| context menu | Fluent | Open, Rename, Delete folder | ✅ | |
