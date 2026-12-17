# RetouchCanvas and the Remove objects window (spec card)

Status: drafted 2026-12-17 (#28, ADR-0024); screenshots looked at, see Gaps
Implementation: `crates/app/ui/retouch_window.slint` → `RetouchCanvas`, `RetouchWindow` (own window, kept above the main window, sized to its content); controller `crates/app/src/library_ui/retouch.rs`; state machine `crates/app/src/retouch_view.rs` (`Session`); jobs `crates/app/src/retouch_run.rs`.
Opened from: nothing yet (ST-31 adds the menu and inspector entries; `LibraryController::open_retouch`).
Gallery rows: "RetouchCanvas: brushing (brushed area tinted with the accent, brush radius 5 %) and the result preview (no tint); portrait photo" (`crates/app/ui/gallery.slint`). The window is in the screenshot scenes `retouch-brushing`, `retouch-running`, `retouch-preview`.

## References (read, not remembered)

| Source | Page | Owns |
|---|---|---|
| NN/G | https://www.nngroup.com/articles/direct-manipulation/ | act on the visible object, immediate feedback, reversible (undo stroke, Clear, Try again) |
| NN/G | https://www.nngroup.com/articles/progress-indicators/ | a wait over 10 s shows progress and can be cancelled |
| Spectrum | https://react-spectrum.adobe.com/react-spectrum/Slider.html | labelled slider for the brush size |
| Fluent 2 | https://learn.microsoft.com/en-us/windows/apps/design/controls/infobar | inline error with severity icon, stays until closed |
| Fluent 2 | https://learn.microsoft.com/en-us/windows/apps/design/controls/dialogs-and-flyouts/dialogs | title relates to the buttons; Esc closes; Enter = default button |

## Anatomy

| Element | Ours | Status | Evidence |
|---|---|---|---|
| top bar | `Bar` with `Icons.paint-brush`, "Brush size" label, std `Slider` (0.5 % to 20 % of the longer side), "Clear" `ActionButton` | ✅ | scene `retouch-brushing` |
| canvas | photo fitted on `surface-canvas`, `radius-m`, library turn applied, no crop | ✅ | gallery row |
| brushed area | white mask image tinted by `Image.colorize` with `Theme.accent` at 50 % (no colour in Rust) | ✅ | scene `retouch-brushing` |
| brush cursor | round `Rectangle`s: 1 px dark ring around a 1 px light ring; follows the pointer; crosshair mouse cursor | ✅ | `RetouchCanvas` |
| bottom row | Brushing: hint, "Done", "Remove" (primary). Running: progress, "Removing…", "Cancel". Preview: "Check the result.", "Try again", "Keep" (primary). Saving: progress, "Saving…" | ✅ | three scenes |
| failure | `InfoBar` severity error with the text; closable (not for "not available"); after a failed save a second action "Close without saving" drops the kept passes and closes (a normal close always saves) | ✅ | `an_unreadable_photo_fails...` |

## States and behaviour

| Rule | Ours | Status | Evidence |
|---|---|---|---|
| Remove | needs at least one stroke; runs as a job; the window stays usable (Cancel) | ✅ | `remove_runs_then_previews...` |
| Keep / Try again | Keep makes the result the base of the next pass and clears the strokes; Try again keeps the strokes | ✅ | `try_again_keeps_the_strokes` |
| Close (Done, Esc, Cmd/Ctrl+W, title bar) | a running removal is cancelled; passes already kept are written (always kept, user decision); an unkept preview is dropped; nothing kept: nothing written | ✅ | `closing_after_keep...`, `closing_without_keep...` |
| save | PNG under `<data>/cleaned`, then `set_cleaned` and one `UpdateMedia` (one undo step); a failed save stays open with the message | ✅ | `a_failed_save_stays_open...` |
| no model | InfoBar "not available in this installation", Remove disabled, no brushing | ✅ | `without_a_model...` |
| keys | Return: Remove / Keep; Esc: Cancel while running, else Done; `[` `]`: brush smaller / larger (x0.8 / x1.25); Cmd/Ctrl+Z: undo last stroke | ✅ | `retouch_window.slint` |
| overlay redraw | at most once per 40 ms tick | ✅ | `render_overlay` |

## Accessibility

Canvas role groupbox, label "Photo – brush over what should be removed"; slider label "Brush size"; buttons by their text; the InfoBar is a polite live region. Brushing itself needs a pointer; the photo can be left unchanged with the keyboard only (Esc).

## Wording

"Remove objects" (title), "Brush size", "Clear", "Brush over what should go.", "Done", "Remove", "Removing…", "Cancel", "Check the result.", "Try again", "Keep", "Saving…", "Close without saving", "Preparing the result…", five failure texts. All through `@tr()` with German entries.

## Gaps

1. Medium, brushing has no keyboard alternative (a pointer is required).
2. Low, the gallery row shows the canvas only; the window is in the screenshot scenes.
3. Low, the progress shows the four model steps, so it moves in quarters.
