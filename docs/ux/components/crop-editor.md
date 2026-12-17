# CropEditor and the Crop area window (spec card)

Status: reviewed 2026-12-17 (#32, ADR-0022; replaces the FocusEditor card)
Implementation: `crates/app/ui/library.slint` → `CropEditor`; window `CropAreaWindow` in `crates/app/ui/crop_area_window.slint` (own window, kept above the main window, sized to its content); controller `crates/app/src/library_ui/crop.rs`; all geometry in `crates/app/src/crop_view.rs` (`CropEdit`, `shown_rect`, `frame_label`). `ChoiceButton` gained an optional `tooltip`.
Opened from: library context menu, timeline clip menu and the inspector's Framing section (photos only; wording is renamed by ST-12).
Gallery rows: "CropEditor: 4:3 photo with a 16:9 frame-shaped rectangle (keyboard focus ring); free rectangle on a portrait photo" (`crates/app/ui/gallery.slint`). The window is in the screenshot scene "crop" (`crop.png` Frame shape, `crop-free.png` Free); handle hover is not shown.

## References (read, not remembered)

| Source | Page | Owns |
|---|---|---|
| Fluent 2 / Windows | https://learn.microsoft.com/en-us/windows/apps/design/controls/dialogs-and-flyouts/dialogs | title relates to the buttons; CloseButton (Esc); DefaultButton = accent, Enter |
| Spectrum | https://react-spectrum.adobe.com/react-spectrum/Dialog.html | heading, content, button group; Cancel precedes the primary button |
| NN/G | https://www.nngroup.com/articles/direct-manipulation/ | act on the visible object, immediate feedback, reversible; keyboard alternative |
| NN/G | https://www.nngroup.com/articles/drag-drop/ | resize handles are subtle; platform resize cursors; generous drag space |
| Apple HIG | https://developer.apple.com/design/human-interface-guidelines/alerts | Cancel leading, default trailing on macOS; Esc cancels |

## Anatomy

| Element | Ours | Status | Evidence |
|---|---|---|---|
| picture | photo fitted on `surface-canvas`, `radius-m`; turned by the library turn | ✅ | gallery row |
| outside dimming | four `Rectangle`s, 50 % black | ✅ | `CropEditor` |
| rectangle | 1 px dark outer + 2 px `accent` `Rectangle` borders (no `Path`, #35) | ✅ | screenshot `crop.png` |
| handles | 8 squares 10 × 10 px, accent fill, 1 px dark border, at corners and edge midpoints; hit tolerance 2.5 % of the shorter side | ✅ accepted deviation (below NN/G's 1 cm) | `crop_view::hit` |
| shape control | two `ChoiceButton`s "Frame shape (16:9)" / "Free"; tooltip "Keep the shape of the video frame" | ✅ | `crop_area_window.slint` |
| buttons | "Whole photo", "Remove" (enabled only if the photo had an area), "Save" primary, "Cancel" (platform order via `DialogButtons`) | ✅ | scene `crop` |
| cursor | move on the body, resize cursors on handles, crosshair outside (the app reports the grip under the pointer) | ✅ | `cursor-grip` |

## States and behaviour

| Rule | Ours | Status | Evidence |
|---|---|---|---|
| no area stored | largest rectangle of the frame shape, centred; Remove disabled | ✅ | `opening_without_an_area...` |
| area stored | the area; shape Frame when it has the frame aspect, else Free | ✅ | `opening_with_a_free_area...` |
| drag body / handle / outside | move / resize / draw a new rectangle; Shift flips the shape lock, Alt resizes from the centre | ✅ | `crop_view` tests, UI tests |
| arrows | move by 1 %; Shift: resize by 1 % | ✅ | `the_crop_window_arrows...` |
| Enter / Esc / Cmd-W / title-bar close | Save / Cancel / Cancel / Cancel | ✅ | `crop_area_window.slint` |
| Save | one `UpdateMedia` through the fixed hook = one undo step; Remove stores `None` (never the whole photo) | ✅ | `dragging_the_body...`, `remove_clears...` |
| Whole photo, shape switch | change the rectangle in the window only; Save commits | ✅ | `the_shape_buttons...` |
| initial focus | the canvas, so arrows work at once | ✅ | `CropEditor` `keys` |

## Accessibility

Canvas role groupbox, label "Crop area", description with the position and size in percent; handles "Resize crop area"; buttons by their text. Keyboard-only completion: arrows, Shift+arrows, shape buttons, Enter / Esc.

## Wording

"Crop area" (title), "Frame shape ({})", "Free", "Whole photo", "Remove", "Save", "Cancel". All through `@tr()` with German entries.

## Gaps

1. Low, the handle hit area is below NN/G's 1 cm; arrow keys are the alternative.
2. Low, no loading or failure state: with no decoded image the canvas is empty and Save stays enabled.
3. Low, the gallery row shows the editor only; handle hover is not shown.

Status legend: ✅ matches · ➖ deliberately omitted · 🔒 owned by the Slint style.
