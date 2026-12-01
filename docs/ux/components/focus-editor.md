# FocusEditor and the Focus point dialog (spec card)

Status: reviewed 2026-09-30
Implementation: `crates/app/ui/library.slint` → `FocusEditor`; window `FocusWindow` in `crates/app/ui/focus_window.slint` (own window, kept above the main window, sized to its content; revised 2026-09-30 on user request: the overlay dialog could scroll); controller `crates/app/src/library_ui/focus.rs`; geometry `crates/app/src/library_view.rs` (`focus_pointer`, `focus_nudge`, `focus_sizes`, `focus_view`, `focus_shown`, `focus_stored`)
Opened from: library context menu "Focus point…" (photos only); the timeline clip menu "Focus point…" (acts on the clicked clip, disabled for a video clip) and the inspector's Framing section (button, only when exactly one single photo clip is selected) (#26). Help text: "The marked area stays visible when the photo fills the frame or is cropped, for example in a collage."
Gallery rows: "FocusEditor: landscape photo with a default circle (keyboard focus ring); portrait photo with a wide ellipse near the top" (`crates/app/ui/gallery.slint`, editor only). The dialog is in the screenshot scene "focus" (`--bin screenshot`); handle hover is not shown.
Design decisions: `docs/ux/decisions/collage-focus.md`

## References (read, not remembered)

| Source | Page | Owns |
|---|---|---|
| Fluent 2 / Windows | https://learn.microsoft.com/en-us/windows/apps/design/controls/dialogs-and-flyouts/dialogs | title relates to the buttons; CloseButton required (safe, rightmost, Esc); PrimaryButton leftmost, SecondaryButton middle; three buttons "sparingly"; DefaultButton = accent, Enter unless the focused control handles Enter, initial focus unless content is focusable; one dialog per window; no dialogs for contextual errors |
| Spectrum | https://react-spectrum.adobe.com/react-spectrum/Dialog.html | Heading, Content, ButtonGroup required; sizes S/M/L; tab order follows children; `autoFocus` set explicitly; `role="dialog"`, labelled by the heading; Cancel precedes the primary button in the ButtonGroup |
| Spectrum | https://react-spectrum.adobe.com/react-spectrum/Slider.html | label, value label, track, handle, fill; `labelPosition` top/side; value label shown with a label; label or `aria-label` required; arrows, Home/End, Page Up/Down |
| Spectrum | https://react-spectrum.adobe.com/react-spectrum/ColorArea.html | closest 2D point control: draggable handle on an area; `aria-roledescription` "2D Slider"; value text names both axes ("Blue: 0, Green: 255"); no built-in visible label; disabled. Keyboard not documented on the fetched page |
| NN/G | https://www.nngroup.com/articles/direct-manipulation/ | act on the visible object, immediate feedback, reversible; precision and accessibility limits → keyboard / numeric alternatives |
| NN/G | https://www.nngroup.com/articles/drag-drop/ | resize handles are "often pretty subtle"; platform standard move / resize cursors; "at least 1cm x 1cm of unused space for dragging" |
| NN/G | https://www.nngroup.com/articles/modal-nonmodal-dialog/ | modal only for information critical to continue or to prevent errors; not for complex decisions needing information outside the modal |
| Apple HIG | https://developer.apple.com/design/human-interface-guidelines/alerts (read via https://developer.apple.com/tutorials/data/design/human-interface-guidelines/alerts.json) | default button trailing, Cancel leading; "Cancel" wording; destructive style for actions not deliberately chosen; Esc cancels |

No NN/G article on image cropping handles was found (searched
`site:nngroup.com image cropping handles`; only the drag-and-drop article
mentions resize handles).

## Anatomy (editor)

| Element | Reference says | Ours | Status | Evidence |
|---|---|---|---|---|
| picture | NN/G DM: continuous representation | photo fitted (contain, `image-fit: fill` in the fitted rectangle) on `surface-canvas`, `radius-m` | ✅ | gallery row |
| centre point | Spectrum ColorArea: one draggable handle | 16 px crosshair (2 px bars) at the centre; click or drag anywhere on the photo moves it | ✅ | `FocusEditor` `move-touch` |
| area | — (ours) | ellipse from two `Path`s: 4 px `badge-backdrop` halo with `selection-tint` fill, plus a 2 px `text` line | ✅ | gallery row |
| outside dimming | — | none; the inside is tinted instead | ✅ | `library.slint` `Path` |
| resize handles | NN/G: handles are subtle; platform resize cursor | two 12 px dots, right edge = width, bottom edge = height; turn accent on hover / press; `ew-resize` / `ns-resize` cursors | ✅ | `handle-touch` |
| handle hit area | NN/G: ≥ 1 cm × 1 cm free space (≈ 38 px) | 24 × 24 px around each 12 px dot | ✅ accepted deviation | Gaps |
| default area | — | circle, radius = ¼ of the shorter picture side | ✅ | `library_view.rs` `focus_view`; gallery row 1 |
| circle / aspect lock | — | no lock; width and height are independent, default is a circle | ➖ independent by design | |
| numeric alternative | NN/G DM: precise alternative; Spectrum Slider | sliders "Area width" and "Area height", 2–150 % of the shorter side, shown as diameter % | ✅ | `main.slint` dialog |
| centre numeric alternative | NN/G DM | arrow keys only (1 %, Shift 10 %), no x / y sliders | ✅ | `FocusEditor` `keys` |

## Anatomy (dialog)

| Element | Reference says | Ours | Status | Evidence |
|---|---|---|---|---|
| title / heading | Fluent: short, relates to the buttons; Spectrum: required | "Focus point" | ✅ | `main.slint` |
| content | Fluent / Spectrum: required | explanatory `BodyText` naming the photo, `FocusEditor`, two sliders, caption | ✅ | `main.slint` |
| primary (default) button | Fluent: accent, Enter; Apple: trailing on macOS | "Save", accent, platform order via `DialogButtons` (`macos: Shell.macos`); Enter saves | ✅ | `focus_window.slint`, scene `focus` |
| safe button | Fluent CloseButton, Esc; Apple: "Cancel" | "Cancel" | ✅ | `main.slint` |
| third button | Fluent: SecondaryButton in the row, sparingly; Apple: no placement rule | "Remove focus point" text `ActionButton` with delete icon in the body next to the caption, shown only if a focus existed; the button row stays Save + Cancel | ✅ accepted deviation | Gaps |
| destructive style for Remove | Apple: destructive style when not deliberately chosen | plain button; chosen deliberately | ➖ deliberate choice; not an undo step (see Gaps) | |
| close (X) | Spectrum: only for dismissable dialogs | the window's title bar close button, same as Cancel | ✅ | `library_ui/focus.rs` `on_close_requested` |
| size | Spectrum S / M / L | width `min(760 px, window − 2 × space-xl)`; editor height `max(160, min(420, window height − 340))` px | ✅ | `main.slint` |

## States

| State | Reference says | Ours | Status | Evidence |
|---|---|---|---|---|
| no focus point yet | — | default circle shown, "Remove focus point" hidden (`focus-had`) | ✅ | `main.slint` |
| focus point set | — | stored ellipse shown, Remove visible | ✅ | gallery row 2; `focus_shown` |
| hover on picture / handle | NN/G: cursor change signals drag | `crosshair` on the photo, `ew-resize` / `ns-resize` on handles, handle turns accent | ✅ | `FocusEditor` |
| dragging | NN/G DM: live feedback | ellipse follows the pointer (`pointer(kind, x, y)`); sliders track via `focus-rx-percent` / `focus-ry-percent` | ✅ | `the_focus_canvas_moves_the_point_and_its_handles_resize` |
| keyboard focus on the editor | Fluent focus visual | 2 px `focus-ring` around the canvas; canvas takes initial focus (`FocusScope` `init`) | ✅ | gallery row 1 |
| picture loading / failed | Primer loading; DESIGN §3 errors | empty canvas while no image (`has-image` false); no message, Save stays enabled | ❌ | Gaps |
| slider disabled | Spectrum `isDisabled` | never | ➖ | |

## Metrics

| Property | Reference | Ours | Status |
|---|---|---|---|
| dialog padding / radius / spacing | DESIGN §2 | 24 px padding, 16 px between rows, no scrolling (sized to content, canvas 240–460 px from the photo's shape) | ✅ |
| outline width | — | 2 px line over a 4 px halo | ✅ |
| handle | NN/G ≈ 38 px | 12 px dot, 24 px hit area | ✅ accepted deviation |
| button height / spacing | DESIGN §2, Fluent 8 px between buttons | `ActionButton` / `DialogButtons` | ✅ |
| sliders | `ValueSlider` card | label above, value right in %, min 2, max 150 | ✅ |

## Behaviour and keyboard

| Rule | Reference | Ours | Status | Evidence |
|---|---|---|---|---|
| click or drag on the picture moves the centre | NN/G DM | pointer down and drag call `pointer(0, x, y)` | ✅ | `focus_edits_map_pointer_positions_through_the_rotation`; interaction test |
| drag handles resize width / height | NN/G DM | right handle = width, bottom = height | ✅ | `the_focus_canvas_moves_the_point_and_its_handles_resize` |
| area stays inside the picture | — | centre clamped to 0–1; size up to 150 % of the shorter side, so the ellipse may reach past the photo edge | ✅ accepted deviation | Gaps |
| arrow keys move the centre | ColorArea-like 2D control; Fluent: arrows = inner navigation | ±1 %, Shift ±10 % | ✅ | `keys`; `focus_nudge`; `keyboard.md` |
| Page Up / Page Down, Home / End | Spectrum Slider | std `Slider`: Home/End from the style, no Page Up / Down | ❌ | Gaps |
| Enter saves | Fluent DefaultButton | `accepted` → `focus-save`; the canvas rejects Return | ✅ | `main.slint` |
| Esc cancels | Fluent CloseButton; Apple | `dismissed` → `focus-cancel`, nothing stored | ✅ | `main.slint`; `focus_close` |
| initial focus | Fluent: default button unless content is focusable | the canvas, so arrows work at once | ✅ | `FocusScope` `init` |
| Save is one undo step | DESIGN §3 | the open project follows as one `UpdateMedia` (Cmd/Ctrl+Z restores its crop); the library value itself has no undo, like the rotation fix (ADR-0013) | ➖ library fixes are not commands (ADR-0013 / ADR-0015) | `media_fixed` in `editor_ui.rs` |
| changes inside the dialog before Save | NN/G DM reversible | live only in the dialog; Cancel discards | ✅ | `focus_close(save: false)` |
| modal is justified | NN/G modal; DESIGN §3 "Dialogs are rare" | a separate tool window above the main window (like Project settings), not a blocking overlay | ✅ | `docs/ux/decisions/collage-focus.md` |
| one dialog per window | Fluent | its own window | ✅ | `focus_window.slint` |
| entry point wording | DESIGN §3: ellipsis on actions that open a dialog | "Focus point…" in the library context menu, photos only | ✅ | `library.slint` |

## Accessibility

| Rule | Reference | Ours | Status |
|---|---|---|---|
| dialog role / label | Spectrum `role="dialog"` | Slint has no dialog role | ➖ Slint limitation (as `dialog.md`) |
| 2D control role | Spectrum ColorArea: "2D Slider" | canvas role slider, label "Focus point", value "{x} % from the left, {y} % from the top" | ✅ |
| slider labels | Spectrum Slider: label required | "Area width", "Area height" | ✅ |
| keyboard-only completion | NN/G DM accessibility | centre by arrows, size by sliders, Enter / Esc | ✅ |
| contrast of outline / handles on any photo | UI 3:1 | dark halo under a light line, dark-edged handles; not measured on a set of photos | ❌ |

## Wording

"Focus point…" (menu), "Focus point" (title), "Save", "Cancel",
"Remove focus point", "Area width" / "Area height" with "{n} %". All through
`@tr()` with German entries. The dialog states the goal ("Click the most
important part of …") and the size basis in a caption.

## Gaps

1. Low (accepted, ADR-0013 / ADR-0015): the library value of a focus point
   has no undo; the open project's change is one undo step, and the dialog
   can be reopened to change or remove the point, as with rotation fixes.
2. Low, no loading or failure state: with no decoded image the canvas is empty
   and Save stays enabled.
3. Low, std `Slider` has no Page Up / Page Down (known Slint limitation,
   see `value-slider.md`).
4. Low, contrast of the outline and handles is not measured; the dual-tone
   halo was judged by eye on the sample photos.
5. Low, handle hit area is 24 px, below NN/G's ≈ 38 px. Accepted: it meets
   DESIGN §2's 24 px minimum, and sliders and arrow keys are alternatives.
6. Low, the ellipse can extend beyond the photo edge (size up to 150 % of the
   shorter side); it is clipped to the canvas. Accepted: it lets the focus
   cover a whole side of a photo.
7. Low, "Remove focus point" sits in the body, not in the button row.
   Accepted: keeps Save + Cancel in platform order; shown only when a focus
   exists.
8. (Resolved 2026-09-30) The overlay dialog became its own window above
   the main window; it no longer scrolls.
9. Low, the gallery row covers the editor only; handle hover and the dialog
   with / without Remove are not shown.

Status legend: ✅ matches · ❌ gap · ➖ deliberately omitted (reason given) ·
🔒 owned by the Slint style, accepted.
