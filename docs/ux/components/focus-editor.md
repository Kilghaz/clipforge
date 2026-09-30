# FocusEditor and the Focus point dialog (spec card)

Status: draft 2026-09-30 (planned, not implemented)
Implementation: `crates/app/ui/library.slint` → `FocusEditor` (planned), dialog on `DialogFrame` / `DialogButtons` (`components.slint`)
Opened from: library context menu "Focus point…" (photos only)
Gallery rows: to be added ("FocusEditor default circle, custom ellipse, handle hover, keyboard focus; Focus point dialog with / without Remove")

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

| Element | Reference says | Ours (planned) | Status | Evidence |
|---|---|---|---|---|
| picture | NN/G DM: continuous representation | photo fitted (contain) in the canvas | ⏳ planned | |
| centre point | Spectrum ColorArea: one draggable handle | crosshair at the focus centre | ⏳ planned | |
| area | — (ours) | ellipse, semi-transparent fill + 2 px outline | ⏳ planned | |
| outside dimming | — | darkened outside area, optional | ⏳ planned (decide on/off) | |
| resize handles | NN/G: handles are subtle; platform resize cursor | two round handles: right edge = width, bottom edge = height | ⏳ planned | |
| handle hit area | NN/G: ≥ 1 cm × 1 cm free space for dragging (≈ 38 px) | — size not specified | ⏳ planned (visible dot can be small; hit area should approach 24–38 px) | |
| default area | — | circle, radius = ¼ of the shorter picture side | ⏳ planned | |
| circle / aspect lock | — | — no "Circle" lock switch | ➖ width and height are independent by design; default is a circle | |
| numeric alternative | NN/G DM: precise alternative to dragging; Spectrum Slider | two `ValueSlider`s "Width" and "Height" below the picture | ⏳ planned | |
| centre numeric alternative | NN/G DM | arrow keys only, no sliders for x / y | ⏳ planned | |

## Anatomy (dialog)

| Element | Reference says | Ours (planned) | Status | Evidence |
|---|---|---|---|---|
| title / heading | Fluent: short, relates to the buttons; Spectrum: required | "Focus point" | ⏳ planned | |
| content | Fluent / Spectrum: required | `FocusEditor` + two sliders | ⏳ planned | |
| primary (default) button | Fluent: accent, Enter, leftmost on Windows; Apple: trailing on macOS | "Save", accent, via `DialogButtons` (platform order) | ⏳ planned | |
| safe button | Fluent CloseButton required, rightmost, Esc; Apple: "Cancel", leading | "Cancel" | ⏳ planned | |
| third button | Fluent: SecondaryButton is the middle button, three-button dialogs "sparingly"; Apple: no placement rule on the fetched page | "Remove focus point" text button at the far left, only when a focus point is set | ⏳ planned (deviates from Fluent's button row; `DialogFrame` has no slot for it yet) | |
| destructive style for Remove | Apple: destructive style when not deliberately chosen | — plain text button; the action is chosen deliberately and undoable | ➖ undo covers it (DESIGN §3) | |
| close (X) | Spectrum: only for dismissable dialogs instead of buttons | none, button row | ➖ Fluent pattern, as `DialogFrame` | |
| size | Spectrum S / M / L; Fluent not stated | — not specified | ⏳ planned (decide: M-like, e.g. 560 px wide) | |

## States

| State | Reference says | Ours (planned) | Status | Evidence |
|---|---|---|---|---|
| no focus point yet | — | default circle shown, "Remove" hidden | ⏳ planned | |
| focus point set | — | stored ellipse shown, "Remove" visible | ⏳ planned | |
| hover on picture / handle | NN/G: cursor change signals drag | — cursors not specified | ⏳ planned (decide: crosshair / move on picture, resize on handles) | |
| dragging | NN/G DM: live feedback | ellipse and sliders follow live | ⏳ planned | |
| keyboard focus on the editor | Fluent focus visual | — not specified | ⏳ planned (focus ring around the canvas) | |
| picture loading / failed | Primer loading; DESIGN §3 errors | — not specified | ⏳ planned (decide: spinner / message, Save disabled) | |
| slider disabled | Spectrum `isDisabled` | never | ➖ | |

## Metrics

| Property | Reference | Ours (planned) | Status |
|---|---|---|---|
| dialog padding / radius / spacing | DESIGN §2 via `DialogFrame` | 24 / 8 / 16 | ⏳ planned |
| outline width | — | 2 px | ⏳ planned |
| button height / spacing | DESIGN §2, Fluent 8 px between buttons | `ActionButton` 32, 8 px | ⏳ planned |
| sliders | `ValueSlider` card | label on top, value right, units "%" | ⏳ planned |

## Behaviour and keyboard

| Rule | Reference | Ours (planned) | Status | Evidence (test / manual check) |
|---|---|---|---|---|
| click or drag on the picture moves the centre | NN/G DM | yes | ⏳ planned | |
| drag handles resize width / height | NN/G DM | right handle = width, bottom handle = height | ⏳ planned | |
| area stays inside the picture | — | clamp centre and size | ⏳ planned (decide) | |
| arrow keys move the centre | ColorArea-like 2D control (keyboard not on the page); Fluent: arrows = inner navigation | ±1 %, Shift ±10 % | ⏳ planned | |
| Page Up / Page Down, Home / End | Spectrum Slider | std sliders provide Home/End; Page keys missing in std (see `value-slider.md`) | ⏳ planned | |
| Enter saves | Fluent DefaultButton (unless the focused control handles Enter) | `accepted` → Save | ⏳ planned | |
| Esc cancels | Fluent CloseButton; Apple | `dismissed` → Cancel, nothing stored | ⏳ planned | |
| initial focus | Fluent: default button unless content is focusable; Spectrum explicit `autoFocus` | — not specified | ⏳ planned (decide: the editor canvas so arrows work at once) | |
| Save is one undo step | DESIGN §3 | `SetFocusPoint` command; Remove = `ClearFocusPoint` | ⏳ planned | |
| changes inside the dialog before Save | NN/G DM reversible | live only in the dialog; Cancel discards | ⏳ planned | |
| modal is justified | NN/G modal: only for info critical to continue; DESIGN §3 "Dialogs are rare … prefer inline editing, inspector panels" | modal dialog from the library context menu | ⏳ planned (see summary: conflicts with DESIGN §3) | |
| one dialog per window | Fluent | via `DialogFrame` host | ⏳ planned | |
| entry point wording | DESIGN §3: ellipsis on actions that open a dialog | "Focus point…", photos only | ⏳ planned | |

## Accessibility

| Rule | Reference | Ours (planned) | Status |
|---|---|---|---|
| dialog role / label | Spectrum `role="dialog"`, labelled by heading | — Slint has no dialog role | ➖ Slint limitation (as `dialog.md`) |
| 2D control role | Spectrum ColorArea: "2D Slider" role description | accessible label "Focus point", value "x 42 %, y 30 %" | ⏳ planned |
| slider labels | Spectrum Slider: label required | "Width", "Height" | ⏳ planned |
| keyboard-only completion | NN/G DM accessibility | centre by arrows, size by sliders, Enter / Esc | ⏳ planned |
| contrast of outline / handles on any photo | UI 3:1 | 2 px outline on bright and dark photos to verify (dual-tone outline may be needed) | ⏳ planned |

## Wording

| String | Rule | Status |
|---|---|---|
| "Focus point…" (menu) | sentence case, ellipsis opens dialog | ⏳ planned |
| "Focus point" (title) | short, relates to Save | ⏳ planned |
| "Save", "Cancel" | Fluent specific verbs; Apple "Cancel" | ⏳ planned |
| "Remove focus point" | verb first, sentence case | ⏳ planned |
| "Width", "Height" + "%" | no punctuation, unit with a space | ⏳ planned |

## Gaps

To be filled after implementation.

Status legend: ✅ matches · ❌ gap · ➖ deliberately omitted (reason given) ·
🔒 owned by the Slint style, accepted · ⏳ planned, not built yet.
