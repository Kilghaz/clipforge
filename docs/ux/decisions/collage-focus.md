# Collages and crop areas — behaviour decisions

(The file name is kept from the first version, which had focus points; the
crop area replaced them in v0.5, ADR-0022.)

The user wants to show several photos or videos at once as one element of
the slideshow, choose how they are laid out and which picture goes where,
and mark the part of a photo that is shown so that cropping never cuts it
(ADR-0015, replaced by the crop area of ADR-0022).

References (read for the spec cards, URLs there): Spectrum ActionGroup and
ColorSwatchPicker (layout picker), Fluent radio buttons and GridView
keyboard, NN/G icon usability, NN/G drag and drop, NN/G direct
manipulation, Fluent dialogs, Spectrum Dialog and Slider, NN/G modal vs
non-modal dialogs. Cards: `components/collage-layout-picker.md`,
`components/collage-slots.md`, `components/crop-editor.md`.

## Making a collage

- **From the timeline:** select 2–6 photo or video clips and choose "Make
  collage" in the clip context menu or the Edit menu (Cmd/Ctrl+G). The
  collage takes the place of the first selected clip and keeps its
  transition and placement; the other selected clips go away. One undo
  step. The item is disabled for fewer than 2, more than 6, or when a colour
  card or a collage is selected.
- **From the library:** select 2–6 photos or videos, context menu "Add as
  collage". The collage is appended like "Add to timeline". Cloud files and
  audio are skipped with the usual status message; if fewer than two
  pictures remain nothing is added and the status line says why.
- **Layout and order:** ClipForge picks the layout and cell order that crop
  least for the pictures' shapes (portraits go into tall cells). The
  duration is the project's photo duration; with videos, the length of the
  shortest video, so they play to its end.
- **Split into clips** (inspector button, context menu, Shift+Cmd/Ctrl+G)
  turns a collage back into one clip per picture at its place, the first
  keeping the transition. One undo step.

- **Add collage** (timeline bar next to Add text, Edit menu): an empty
  collage after the clip under the playhead, selected, so the inspector
  shows the drop target (ADR-0016).
- **Filling from the library:** drag photos or videos onto the Pictures
  canvas in the inspector (the canvas and the drag ghost light up); they go
  before the cell under the pointer. Or right-click them in the library and
  choose "Add to collage" (enabled while one collage with room is selected;
  appends). The layout follows the new count; the order stays. More than
  six, doubles and audio are left out with a status line.

## Editing a collage (inspector)

Shown when exactly one collage is selected; with several, the shared
sections (duration, transition) still apply to all.

- **Layout:** `CollageLayoutPicker` (28 px tiles, so four fit the 264 px
  column) with the layouts for this number of pictures; the chosen layout's name is shown as a caption under it (NN/G:
  labels visible, not only in tooltips). One tab stop, arrow keys stop at
  the ends (Fluent), Home / End.
- **Pictures:** `CollageSlots`, a small copy of the frame with each cell's
  thumbnail and number. Click a cell to pick it (accent ring, caption "Click
  another picture to swap"), click another to swap them; click it again or
  Escape to put it down. Dragging a cell onto another swaps too, with a
  ghost of the picture under the pointer and a drop highlight. Keyboard:
  ← ↑ go to the previous cell, → ↓ to the next (cell order is reading
  order, which stays unambiguous in uneven layouts), Home / End, Space or
  Enter picks and then swaps. Every swap is one `SetCollage`. The slots show
  exactly the monitor's section of each picture (same crop area).
- **Removing:** every cell has a remove button (×, tooltip "Remove from
  collage"), always visible; Delete / Backspace removes the focused cell. The
  layout follows the smaller count; an emptied collage shows "Drop photos or
  videos here". One undo step each.
- **Picture menu:** right-click on a cell (it gets the focus ring; a picked
  cell stays picked) or Menu key / Shift+F10 on the focused cell. Items, with
  the library's names: Crop area… (disabled for videos), Rotate left,
  Rotate right (turn only that cell, #34), Transform (the cell's transform
  mode, disabled for videos), Tags, Show in library, Show in folder, Remove
  from collage.
  They act on that picture only, never on the library selection. New tag…
  goes through Show in library (the picture becomes the library selection),
  then opens the library's tag popup. Remove from collage is the × button.
- **Spacing:** `ChoiceGroup` None / Thin / Wide. **Background:**
  `SwatchGroup` with the title card colours.
- **Videos:** caption "Videos play from the start without sound. The
  collage lasts at most {duration}." The duration slider stops there (the
  command clamps; the slider shows the clamped value).
- Framing, motion and audio sections hide for collage-only selections
  (they do not apply).

## Timeline

- A collage clip shows its layout in miniature with each cell's thumbnail,
  a type stripe in the new `collage` token and the footer "Collage · 4
  pictures". Accessible name "Collage, 4 pictures, 4.0 s".
- **Miniature crop (#12):** each cell is cropped to its picture's crop area
  at the shape it has on the card and turned like the monitor, never
  stretched. A single clip with "Fill frame" shows the crop area; "Fit
  inside" shows the whole picture letterboxed on the canvas colour. Computed
  by `editor_view::thumb_crop` on every sync from the stored thumbnail, so
  a changed crop area, framing or rotation shows at once without a new
  thumbnail or render.
- Trimming a collage changes its duration like a photo's and stops at the
  shortest video.

## Crop area (library)

- **Where:** library context menu and the app's Library menu "Crop area…",
  enabled when exactly one photo is selected (videos are not supported: a
  moving subject has no single area). Also from the timeline clip menu, the
  picture menu of a collage cell and the inspector's Framing section.
  Its own window, owned by the main window and kept above it like Project
  settings; sized to its content so nothing scrolls; the title bar's close
  button cancels. Spec card: `components/crop-editor.md`.
- **Window:** title "Crop area", the photo fitted in a canvas (turned as
  the library shows it), the area drawn as a rectangle with eight handles;
  the part outside is darkened. Drag the body to move, a handle to resize,
  outside to draw a new rectangle; Shift flips the shape lock, Alt resizes
  from the centre; arrows move 1 %, Shift+arrows resize 1 %. Buttons:
  "Whole photo", "Remove" (only when an area is stored), Save (primary) and
  Cancel; Enter saves, Escape cancels.
- **Effect:** saved in the library (all projects); projects that use the
  photo follow at once as one undo step (like a rotation fix); undo and
  redo also restore the library's crop area (and the other fixes), so it
  stays after reopening; the preview updates. The area is never cut: a Fill
  frame clip or a collage cell shows the smallest frame-shaped window that
  contains it, and the rest of the photo shows around it.
- **Library:** the details panel of a single photo has a "Crop area" row
  ("Set" / "Not set (whole photo)") with an edit button that opens the
  window.
- **Old focus points:** the library migration (schema v4) and the project
  file reader turn each focus point into the smallest frame-shaped
  rectangle around its ellipse (ADR-0022).

## Tests first

- `editor_view::tests::a_collage_is_made_from_two_to_six_pictures_in_one_step`
- `editor_view::tests::a_collage_splits_back_into_clips`
- `editor_view::tests::collage_cells_swap_and_layouts_change_in_place`
- `editor_view::tests::trimming_a_collage_stops_at_its_shortest_video`
- `editor_view::tests::media_refs_carry_the_crop_area_and_cleaned_copy_of_photos_only`
- `crop_view` tests (pointer positions through the rotation)
- `ui::interaction` rows for the slot swap and the crop area drag.

## Scenes

`populated` gains a collage clip; `collage` (inspector with a selected
collage), `crop` (the window) and the gallery rows for the three new
components.

## Single photo clips (#26)

A single photo clip opens the crop area window from the timeline clip
menu and from the inspector's Framing section. The menu entry acts on the
clicked clip even if other clips are selected; it is shown for a single
photo or video clip (not a collage or colour card) and enabled only for a
photo. The inspector button appears only when exactly one single photo clip
is selected. A "Fit inside" clip keeps its framing; there is no automatic
switch to "Fill frame". The crop area stays per photo, saved in the library.
The window's help text now says the area stays visible when the photo fills
the frame or is cropped.
