# ExportWindow (spec card)

Status: draft 2026-09-25
Implementation: `crates/app/ui/export_window.slint` → `ExportWindow`, state in `ExportState`
Screenshot scenes: `export` (Advanced open), `export-running`, `export-done`,
`export-small` (scrolling), `export-blurry` (blurry-photos question, #30); toolbar: `export-background`
Gallery row: `BlurryPhotoList`

## References (read, not remembered)

| Source | Page | Owns |
|---|---|---|
| NN/G | https://www.nngroup.com/articles/modal-nonmodal-dialog/ | non-modal windows for work the user keeps next to the main task; modals interrupt |
| Fluent 2 / Windows | https://learn.microsoft.com/en-us/windows/apps/design/controls/dialogs-and-flyouts/dialogs | button row, safe button, default button, Esc |
| Apple HIG | https://developer.apple.com/design/human-interface-guidelines/windows | panels / auxiliary windows; Cmd+W closes a window |
| NN/G | https://www.nngroup.com/articles/progress-indicators/ | percent done, approximate time, stop |

## Anatomy

| Element | Reference says | Ours | Status | Evidence |
|---|---|---|---|---|
| title bar | OS window, title names the task | "Export video" / "Video exportieren", app icon | ✅ | app |
| body | form content, scrolls when taller | std `ScrollView`, scrollbar only when needed, 12 px gutter | ✅ | `export-small` |
| button row | fixed at the bottom | `DialogButtons`, platform order | ✅ | all export scenes |
| hairline | more content below | 1 px above the buttons while scrolled up | ✅ | `export-small` |

## States

| State | Reference says | Ours | Status | Evidence |
|---|---|---|---|---|
| idle | | "Export…" (default) + "Close" | ✅ | `export` |
| running | percent, time left, stop | progress, "about 3 min left", controls disabled; "Close" (hides, export continues) + "Cancel export" | ✅ | `export-running` |
| done | say what happened | result row with "Show in Finder / Explorer"; "Close" default, "Export again…" | ✅ | `export-done` |
| failed / warning | | error / warning icon with the message | ✅ | code |
| checking sharpness (#30) | NN/G status visibility | "Checking sharpness…" (polite live region); "Export…" disabled; an option change or closing ends the wait | ✅ | code, tests |
| blurry-photos question (#30) | Fluent: one dialog per window, safe button; Primer: say what to do | in-window `DialogFrame` "Some photos look blurry": text, list of up to six rows (`SharpnessBadge`, name, "sharpness N"; each row a button "Show … on the timeline", scrolls beyond six), "Export anyway" (default, Return) and "Cancel" (Esc); a row closes the window and selects the clip | ✅ | `export-blurry`, ui tests |
| hidden while running | status stays visible | toolbar `ExportStatusButton`; click brings the window back | ✅ | `export-background` |

## Metrics

| Property | Reference | Ours | Status |
|---|---|---|---|
| width | | 520 preferred, 460 min, resizable | ✅ |
| height | sized by content | fitted to the content when opened and when Advanced toggles, 320..760; content scrolls beyond | ✅ |
| padding | DESIGN.md dialog padding 24 | 24 (right: 12 + 12 gutter) | ✅ |

## Behaviour and keyboard

| Rule | Reference | Ours | Status | Evidence |
|---|---|---|---|---|
| non-modal | NN/G | the editor stays usable; project copied at export start | ✅ | manual-checks M6 |
| one instance | | "Export…" / menu / toolbar status bring the same window back | ✅ | `interaction::the_toolbar_status_button_brings_the_export_window_back` |
| Esc, Cmd/Ctrl+W close | Fluent Esc, Apple Cmd+W | close (hide); never cancels an export | ✅ | `interaction::closing_the_export_window_never_cancels_and_enter_after_success_closes` |
| title-bar close | | hides; export continues | ✅ | code (`on_close_requested`) |
| Enter | default button | Export…, or Close right after success | ✅ | same test |
| main window closes | | export window closes too | ✅ | code |
| focus return | | not handled (OS decides) | ➖ | |

## Accessibility

| Rule | Reference | Ours | Status |
|---|---|---|---|
| window title | | "Export video" | ✅ |
| controls labelled | | accessible labels on pickers, switch texts | ✅ |
