# ADR-0014: Projects live in an app-managed folder

Date: 2026-09-29
Status: Accepted

## Context

Projects were JSON files the user placed anywhere through save dialogs;
nothing remembered them, and the app resumed only the last session. The
user wants project metadata (title, event date, created, modified) and a
project browser to find earlier slideshows.

## Decision

- Projects are stored in `<data>/projects/<uuid>.clipforge.json` and saved
  automatically (the existing autosave also writes the project's own file;
  a new project gets its file once it has content). There is no save
  dialog; "Save a copy…" writes a file anywhere, "Open a file…" copies an
  outside project into the folder.
- Metadata lives in the project file: `name` (the title), `event_date_ms`,
  `created_at_ms`, `modified_at_ms` (set on save). Title and event date
  change through `Command::SetProjectInfo` (undoable).
- The browser reads summaries (title, dates, clip count, length, cover
  media) from `projects/index.json`, a cache keyed by file name and
  modification time, so it opens fast with many large projects.
- At startup the last session's project is reopened if its file still
  exists (or it is an unsaved project with content); otherwise the browser
  shows. File > Close project forgets the session and shows the browser.
  A session from before this change that points outside the folder is
  copied in.

## Consequences

- Users no longer choose where projects go; sharing uses "Save a copy…".
- Deleting in the browser deletes the file (after a confirmation).
- The crash-recovery session stays as it is; it now always points into the
  projects folder.
