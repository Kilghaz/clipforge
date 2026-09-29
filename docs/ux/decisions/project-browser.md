# Projects and the project browser — behaviour decisions (2026-09-29)

The user wants project metadata (title, event date, created and modified
dates) and a browser to find and open earlier projects. Architecture:
ADR-0014.

References: Fluent "Dialogs and flyouts", "List view and grid view",
"Menus and context menus"; Primer "Saving" (automatic saving, no
explicit save needed), "Empty states"; NN/G "Confirmation dialogs" (only
for destructive actions), "Recognition rather than recall" (covers and
titles over file names).

## Decisions agreed with the user

- Projects are kept in an app-managed folder and saved automatically.
- The browser shows at startup only when no project can be reopened
  (first run, project closed, project deleted) and on File > Open….
- Metadata: title, event date, created date, last modified date.

## Browser window

- Its own window ("Projects"), like Export and Settings; the editor stays
  behind it. Closing it keeps the current project.
- Projects and Settings always stay above the main window (user request,
  2026-09-30): owned windows on Windows, child windows on macOS (they
  move with the main window there), never "always on top" of other apps.
- The main window's title is "<project title> – ClipForge".
- Header: search (title), sort (Last modified, Event date, Title,
  Created), "Open a file…", primary "New project".
- Cards in a grid: cover (first photo or video of the project), title,
  event date, "12 clips · 2:30", "Edited 2026-09-29". The open project is
  marked "Open".
- Double-click / Enter opens (and closes the browser). Context menu: Open,
  Rename (inline), Duplicate, Show in folder, Delete… (confirmation: "Delete
  "Italy 2026"? The project file is removed; your photos and videos stay.").
  Deleting the open project leaves an empty new project in the editor.
- Empty state: "No projects yet" with "New project".
- Keyboard: arrows move, Enter opens, F2 renames, Delete asks, Esc closes.

## Metadata in the editor

- Inspector "Project" section: Title field (empty shows "Untitled
  slideshow" as placeholder), Event date (button with the date, date
  picker; unset shows the earliest capture date as a suggestion), and a
  caption "Created …, edited …". Title and event date are undoable.
- The window / toolbar shows the title; the export suggests "<title>.mp4".

## Saving

- Changes save a moment after each edit (the autosave); the "unsaved" dot
  goes away. Cmd/Ctrl+S saves at once. "Save as…" becomes "Save a copy…".
- File > Close project: back to the browser.

## Tests first

- core: `SetProjectInfo` and its inverse; old files get empty metadata.
- app `projects`: list with summaries from the index (and refreshed when
  a file changes), new path, import copies, duplicate, delete, search and
  sort; startup decision (session project exists / deleted / empty).
- interaction: a card opens on the default action.
