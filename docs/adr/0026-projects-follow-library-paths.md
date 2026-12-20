# ADR-0026: Projects follow the library's file paths

Date: 2026-12-20
Status: Accepted; amends ADR-0013 (self-contained projects) for file paths

## Context

A project copies a media item's path from the library when it is added
(`editor_view::media_ref_for`) and kept it for good: on open only the
library's fixes (date, rotation, crop area, cleaned copy) were taken, and a
collage test pinned "projects keep their own paths". ADR-0013 says projects
stay self-contained and carry the effective values in their `MediaRef`s.
When a file moved (a OneDrive folder that went away) and was imported again
from its new place, the library knew the new path but every project kept
the old one, and the song played silently (#43). AGENTS.md rule 2 makes
commands the only way to change a project.

## Decision

- The library owns a medium's current path. A project's reference takes
  the record's path (matched by media id) when the project opens or
  resumes, also for records that cannot give a whole reference (not
  probed, unreadable), and while it is open whenever the library sends
  `ItemUpdated` for an item it uses (relink by re-import or rescan).
- Taking the path is **not a command**, a deliberate exception to rule 2:
  it is the same file, not a user edit. No undo step, no unsaved changes;
  after undo or redo the library's path is applied again, so an old step
  never brings back a path the file has left. The new path is written with
  the next save.
- Projects still carry the path (last known), so they open without the
  library; when the library has no record, the project's path is used.

## Consequences

- One move fixes every project that uses the file, without re-adding it.
- A saved project file can differ from what the editor shows until the
  next save; that is harmless because opening applies the library's path.
- Reverses the earlier "projects keep their own paths" behaviour (collage
  test renamed `projects_adopt_the_library_fixes_and_paths`).
- Missing files are found by a background existence check in `app`
  (`editor_ui::missing`), never in `core` or on the UI thread.
