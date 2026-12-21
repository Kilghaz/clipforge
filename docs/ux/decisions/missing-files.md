# Moved and missing files: behaviour decisions (2026-12, #43)

User task: keep a slideshow working when a photo, video or song file moved
(another folder, a cloud folder that went away), and see at once which ones
are gone instead of hearing silence.

Sources: Primer "Notification messaging" and "Degraded experiences" (say
what is wrong where it is, keep working), Spectrum "Inline alert" and
"Badge", Fluent "InfoBar", NN/G "Error message guidelines" (what happened,
what to do), DESIGN.md §3 (undo covers user edits only).

Decisions:

- **Re-import relinks.** Importing a file whose content the library
  already knows, while the stored file is gone, moves the library record to
  the new place and clears "missing" (as the watched-folder rescan does).
  A copy of a file that still exists stays a duplicate of the first one.
- **Projects follow the library.** A project's songs and clips use the
  library record's current path (by media id): when a project opens and
  whenever the library updates an item the open project uses. This is not
  an edit: no undo step, no unsaved changes; undo and redo never bring an
  old path back (ADR-0026, an exception to "commands are the only way").
- **Where "missing" comes from.** A background job checks that each file of
  the open project exists: on open, when a path changes, when the library
  updates an item the project uses. Never on the UI thread (cloud and
  network folders can be slow). A file put back without the library
  noticing shows as found after the next of these (or a rescan).
  Updates that change neither the path nor the missing mark (a probe, a
  sharpness score) start no check; a new check cancels the previous one.
- **Playback.** A relink of a song or a video with sound while playing
  restarts the sound at the playhead, so it is heard at once.
- **Timeline.** A clip card whose file (or a collage picture's file) is
  missing shows its last thumbnail faded to 40 % and a warning badge first
  in the left badge row; the tooltip and the accessible name say "File
  missing: <path>". A song block swaps its music icon for the warning icon,
  gets a 1 px warning outline (selection keeps its own border) and the same
  tooltip and name.
- **Inspector.** Selected clips with a missing file: a warning `InfoBar`
  under the context line ("File missing" / "{n} files missing", the first
  path as message), with the advice below ("It was moved or deleted. Import
  it again from where it is now."). Song rows show the warning icon and
  "File missing: <path>" instead of the length.
- **Colour never alone.** Icon, text and accessible name carry the meaning.
- **Out of scope:** finding moved files by content (#5), warning before
  export, watching OneDrive/iCloud folders on Windows.
