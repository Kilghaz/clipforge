# Text snapping on the timeline: behaviour decisions (2026-10, #7)

User task: line a text up with the start or end of a photo or video on the
timeline without hunting for the exact pixel, and switch that help off when
a text must sit somewhere else.

Sources: Premiere Pro and DaVinci Resolve (snapping toggle, S key, snap
line), Spectrum "Toggle button" and Fluent "Toggle button" (icon button with
a pressed state), Apple HIG "Toolbars", NN/G "Visibility of system status"
(the guide line) and "User control and freedom" (per-drag override, Esc).

Decisions:

- Targets are clip starts and ends only (no playhead, no other texts).
- The playhead snaps too (v0.7): pressing or dragging on the ruler or empty
  strip space lands on a clip edge within reach; Cmd / Ctrl inverts it. Home,
  End and the frame steps are exact.
- Capture distance is 8 px at any zoom; the nearest target wins.
- The guide (1 px, `Theme.guide`, like the preview guides) shows only while
  the snapped edge of the text sits on the clip edge.
- Cmd (macOS) / Ctrl (Windows) inverts snapping for this drag only.
- Snapping is an app-wide setting, on by default, kept in the settings file.
- Three controls always show the same state: the toolbar toggle (icon
  "Align Start Horizontal", checked = on, tooltip "Snap texts to photos and
  videos (S)", state in the accessible name), View > Snapping (checked) and
  the S key. All three end in `set-snapping(on)`; Rust stores the state and mirrors it
  back. The menu item is two-way bound (`checked <=> snapping`) and passes
  its own `checked`, because Slint flips a checkable item before `activated`
  runs.
- S is handled by the editor's key scope, so text fields keep the letter; it
  is not a menu shortcut (a plain letter must not be window-wide).
- Without snapping, text times fall on whole frames.
- A drag is one undo step; Esc puts the text back.

Components reused: `IconButton` (checkable), a `Theme.guide` 1 px line.
Fluent has no magnet icon; "Align Start Horizontal" (items against a
vertical line) was chosen by the user.
