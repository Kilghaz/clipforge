# M8 crash recovery — behaviour decisions

The user wants to lose no work when ClipForge crashes or is killed, and to
know that it happened.

References: Fluent "InfoBar" (inline, non-blocking app-state message, stays
until closed, severity with icon *and* text, optional action button), NN/G
"Error message guidelines" and "Visibility of system status", DESIGN.md §3
("never lose work").

## Decisions

- **Autosave** stays as it is (3 s after the last change, atomic write), but
  the file now also records the project's file path and whether it has
  unsaved changes. Every start (clean or not) resumes the last session with
  its title, "•" marker and Save target intact. Older autosaves still load.
- **Crash detection:** a marker file exists while the app runs and is
  removed on a clean exit; finding it at start means the last session ended
  abnormally (crash, kill, power loss).
- **Crash report:** a panic hook writes `crash-<time>.log` (version, OS,
  message, backtrace) to the data folder. Nothing is sent anywhere.
- **Feedback after a crash:** an InfoBar (Warning) under the editor toolbar:
  title "ClipForge quit unexpectedly", message "Your work was restored from
  the automatic save." (or "Nothing needed restoring." without a session),
  action "Show crash report" when a report exists (selects it in Finder /
  Explorer), close button. It does not come back until the next crash.
- No dialog: the work is already restored, nothing must be decided (Fluent:
  ContentDialog only for information the user must act on).
- Undo: none; restoring replaces nothing the user had in this session.
- Keyboard: the InfoBar buttons are in the Tab order after the toolbar.
- Second instance running at the same time would see the marker and show
  the bar once; accepted (no single-instance lock yet).
- Scene: `recovered` (editor with the InfoBar), gallery rows for InfoBar.

## Tests first

- `session::tests::*` (envelope round trip, legacy autosave, marker left
  behind, newest crash report, report contents)
- `history::tests::a_restored_unsaved_session_stays_dirty_until_saved`

## Addendum: damaged library file

If `library.sqlite` cannot be read (disk error, half-copied), the app no
longer refuses to start: the file is moved aside as
`library.sqlite.damaged-<time>`, a fresh library starts, and the library
panel shows a stacked Warning InfoBar ("The library had to be started
fresh … Add your folders again; your photos, videos and projects are not
affected.", action "Show old file"). A catalogue from a newer app version is
still an error (never discard newer data). Scene `library-rebuilt`.
