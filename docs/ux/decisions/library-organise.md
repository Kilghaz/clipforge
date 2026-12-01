# Library organisation — behaviour decisions (2026-09-29)

The user wants to organise the library: tags with a label and colour
(filterable), virtual nested folders, fix capture date and rotation, a list
view with columns and thumbnails, a mark for media used in the open project
(and a filter for unused media), and folders that update by themselves.
Architecture: ADR-0013.

References: Fluent "List view and grid view", "Breadcrumb bar", "Tree view"
(not used, see below), "Menus and context menus" (checkable items,
submenus), Spectrum "Table", "Tag", "Action bar", NN/G "Filters vs facets",
"Breadcrumbs", "Contextual menus", Primer "Empty states".

## Decisions agreed with the user

- Metadata fixes stay in the library (files are never changed); editable:
  capture date / time and rotation.
- Folders are nested; every item is in at most one folder (tags cover
  "belongs to several groups").
- Imported folders are watched live.

## Browsing and folders (file-browser model)

- The panel shows one folder at a time. A breadcrumb bar under the header
  ("Library › Holidays › Italy") navigates up; the top level is "Library"
  and shows the folders plus the items that are in no folder, so existing
  libraries look as before.
- Folders show first, as tiles (grid) or rows (list). Double-click or Enter
  opens a folder; Backspace / Alt+↑ goes up.
- "New folder" (breadcrumb bar button, context menu on empty space) creates
  "New folder" in the current folder with its name ready for typing.
  Rename: F2 or context menu. Delete folder: see "Deleting a folder (#23)".
- Moving items: drag them onto a folder tile / row or a breadcrumb segment,
  or context menu "Move to folder ▸" (all folders, indented, plus
  "Library"). Imports land in the folder that is open.
- Any search or filter (text, type, tags, "Unused only") lists matching
  items from the open folder and all its subfolders, without folder tiles;
  the list view shows each item's folder under its name.
- The import buttons are renamed "Import files…" / "Import folder…" so they
  are not mistaken for virtual folders.
- A tree sidebar was rejected: the panel is 280–600 px wide and a sidebar
  would leave one or two grid columns.

## Tags

- A tag has a label and one of eight colours (red, orange, yellow, green,
  teal, blue, purple, grey), shown as a dot.
- Filter bar "Tags" button opens a flyout: every tag with a checkbox
  (filter), its colour, and edit / delete on hover; "New tag" at the end.
  Checked tags narrow the view: items must have **all** checked tags (like
  the other filters). Active tags show as removable chips under the bar.
- Assigning: context menu "Tags ▸" with a checkable item per tag (checked
  when every selected item has it; toggling applies to the whole
  selection) and "New tag…". The inspector shows the item's tags as chips
  with a remove ×.
- Grid cells show up to three tag dots at the bottom left; list rows show
  chips.

## Used in this project

- Items used by a clip or song of the open project show a badge (check in a
  circle, tooltip "In this project"); list view has a column for it.
- Filter bar toggle "Unused only" hides them; it updates as clips are added
  or removed.

## List view

- A grid / list toggle in the filter bar (per session for now).
- Rows 56 px with a 48 px thumbnail; columns Name, Date, Type, Length,
  Size, Tags, In project; the folder shows under the name while searching.
  Narrow panels drop columns from the right (Size first). Clicking a column
  header sorts by it (again: reverses).
- Selection, keyboard (↑ ↓, Shift, Cmd/Ctrl, Space, Enter adds to the
  timeline) and drag to the timeline work as in the grid.

## Metadata fixes

- Inspector (one item): the capture date has an edit button: date picker,
  then time picker (std-widgets `DatePickerPopup` / `TimePickerPopup`),
  UTC like the file's value. An edited value shows "(edited)" and "Use the
  date from the file". Setting one date for several items is left for a
  follow-up ("shift dates" for a wrong camera clock fits better).
- Rotation: "Rotate left" / "Rotate right" in the inspector and the context
  menu (whole selection); thumbnails update; "Reset rotation" when edited.
- Clips of the open project that use the item follow the fix (one undo
  step); new clips get it anyway.

## Watched folders

- Every imported folder is watched. At startup a rescan runs in the
  background (progress in the status bar only when it finds something).
  While running, changes appear within a few seconds.
- A vanished file keeps its place, tags and folder and shows a "File
  missing" badge; if it comes back or moved within a watched folder it is
  relinked. "Remove from library" removes missing items like any other.
- Settings window, new section "Watched folders": the list with "Stop
  watching" per folder (the items stay in the library).

## Deleting a folder (#23)

- Delete removes the folder, every subfolder and all their items from the
  library (replaces "items move up a level"); files on disk are never touched
  and watched roots inside the subtree stop importing.
- A folder with items or subfolders asks first: `Delete folder "X"?` with the
  item count of the whole subtree and "the files on disk are not deleted";
  Delete / Cancel, Return deletes, Esc cancels (as the project browser's
  confirmation). An empty folder is deleted without asking.
- If the open folder (or an ancestor) is deleted, the library shows the
  deleted folder's parent. Selected items that were removed leave the
  selection. Errors are logged, not shown.

## Keyboard

- Enter on a folder opens it; Backspace / Alt+↑ goes up; F2 renames the
  focused folder; Delete on a folder deletes it (asks first, see #23).

## Tests first

- library: schema v2 migration from v1 keeps data; tags CRUD and filter
  (all-of); folder create / rename / move / delete (subtree, #23); query
  scoped to folder subtree; overrides change sort time and effective
  values; watched roots stored; missing flag; rescan adds / marks / relinks.
- app `library_view`: breadcrumb path, folder rows before items, tag chips,
  used-in-project set and "unused only" filter, list column layout by
  width, header sort mapping.
- interaction: double-click opens a folder; context menu Tags toggles.
