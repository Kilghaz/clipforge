# Editor bars and the sidebar — behaviour decisions (2026-09-30)

The user wants a leaner editor: project settings in their own window,
timeline actions on the bar above the timeline, and no toolbar buttons for
things the app menu and shortcuts already offer.

References: Fluent "Command bar" (icon-only commands with tooltips, most
used first, overflow into menus), Apple HIG "Toolbars" (only frequent
actions; everything also in the menu bar), NN/G "Icon usability" (icons
with tooltips; distinct shapes for distinct actions).

- Toolbar: library toggle, the project title (centred) and, only while an
  export runs or its result is unseen, the export status button. Undo /
  Redo, Add text, Export… and Settings are gone from it: they are in the
  menus with Cmd/Ctrl+Z, Shift+Cmd/Ctrl+Z, Cmd/Ctrl+T, Cmd/Ctrl+E,
  Cmd/Ctrl+,.
- Timeline bar: play and time on the left, zoom on the right, and centred
  icon-only buttons (32 px like every icon button): Select all clips,
  Remove from timeline (disabled without a selection), Remove gaps
  (disabled without a selection, and when the selection has no gaps), a
  vertical divider, Add opening title (H1), Add closing card (flag), Add
  text (T). Tooltips name the action and its shortcut.
- "Remove gaps" uses arrows pressing together from both sides: Fluent's
  "Arrow Minimize Vertical" turned 90° (`xtask fluent_icons` DERIVED).
- Narrow editors (900 px window with the library open, ~315 px): below
  600 px the adding buttons give way (they are in the Edit menu), below
  420 px the time shows the position only (the ruler shows the length).
- Project settings (title, event date, created / edited, orientation)
  move from the inspector into their own window, opened from the app menu
  "Project settings…" next to "Settings…", owned by the main window; the
  inspector keeps only what applies to clips.
