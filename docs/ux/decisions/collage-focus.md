# Collages and focus points — behaviour decisions

The user wants to show several photos or videos at once as one element of
the slideshow, choose how they are laid out and which picture goes where,
and mark the important part of a photo so that cropping never cuts it
(ADR-0015).

References (read for the spec cards, URLs there): Spectrum ActionGroup and
ColorSwatchPicker (layout picker), Fluent radio buttons and GridView
keyboard, NN/G icon usability, NN/G drag and drop, NN/G direct
manipulation, Fluent dialogs, Spectrum Dialog and Slider, NN/G modal vs
non-modal dialogs. Cards: `components/collage-layout-picker.md`,
`components/collage-slots.md`, `components/focus-editor.md`.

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
  exactly the monitor's section of each picture (same focus crop).
- **Removing:** every cell has a remove button (×, tooltip "Remove from
  collage"), always visible; Delete / Backspace removes the focused cell. The
  layout follows the smaller count; an emptied collage shows "Drop photos or
  videos here". One undo step each.
- **Picture menu:** right-click on a cell (it gets the focus ring; a picked
  cell stays picked) or Menu key / Shift+F10 on the focused cell. Items, with
  the library's names: Focus point… (disabled for videos), Rotate left,
  Rotate right, Tags, Show in library, Show in folder, Remove from collage.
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
- **Miniature crop (#12):** each cell is cropped around its picture's focus
  at the shape it has on the card and turned like the monitor, never
  stretched. A single clip with "Fill frame" crops around the focus; "Fit
  inside" shows the whole picture letterboxed on the canvas colour. Computed
  by `editor_view::thumb_crop` on every sync from the stored thumbnail, so
  a changed focus, framing or rotation shows at once without a new
  thumbnail or render.
- Trimming a collage changes its duration like a photo's and stops at the
  shortest video.

## Focus point (library)

- **Where:** library context menu "Focus point…", enabled when exactly one
  photo is selected (videos are not supported: a moving subject has no
  single point). Its own window (user request 2026-09-30: the first version
  was an overlay dialog that could scroll), owned by the main window and
  kept above it like Project settings; sized to its content so nothing
  scrolls; the title bar's close button cancels.
- **Dialog:** title "Focus point", one sentence of help, the photo fitted in
  a canvas (turned as the library shows it), the focus drawn as a crosshair
  with an ellipse; the area outside is darkened slightly so the marked part
  reads. Click or drag anywhere on the photo moves the centre; round
  handles on the right and bottom edge of the ellipse change its width and
  height (24 px hit area, resize cursors). Two sliders "Area width" and
  "Area height" (percent of the photo's shorter side) do the same.
  New focus points start as a circle in the middle, a quarter of the
  shorter side in radius.
- **Keyboard:** the canvas has focus when the dialog opens; arrow keys move
  the centre 1 % (Shift: 10 %), Enter saves, Escape cancels.
- **Buttons:** Save (primary) and Cancel in the platform order. "Remove
  focus point" is a text button in the body under the sliders (only when
  one is set), so the Fluent button row keeps two buttons.
- **Effect:** saved in the library (all projects); projects that use the
  photo follow at once as one undo step (like a rotation fix); undo and
  redo also restore the library's focus point (focus only, not rotation or
  date), so it stays after reopening; the preview updates. A focus is used in collage cells and for "Fill frame".
- **Library:** the details panel of a single photo has a "Focus point" row
  ("Set" / "Not set (centre)") with an edit button that opens the dialog.

## Tests first

- `editor_view::tests::a_collage_is_made_from_two_to_six_pictures_in_one_step`
- `editor_view::tests::a_collage_splits_back_into_clips`
- `editor_view::tests::collage_cells_swap_and_layouts_change_in_place`
- `editor_view::tests::trimming_a_collage_stops_at_its_shortest_video`
- `editor_view::tests::media_refs_carry_the_focus`
- `library_view::tests::focus_edits_map_pointer_positions_through_the_rotation`
- `ui::interaction` rows for the slot swap and the focus drag.

## Scenes

`populated` gains a collage clip; `collage` (inspector with a selected
collage), `focus` (the dialog) and the gallery rows for the three new
components.

## Single photo clips (#26)

A single photo clip opens the focus point window from the timeline clip
menu and from the inspector's Framing section. The menu entry acts on the
clicked clip even if other clips are selected; it is shown for a single
photo or video clip (not a collage or colour card) and enabled only for a
photo. The inspector button appears only when exactly one single photo clip
is selected. A "Fit inside" clip keeps its framing; there is no automatic
switch to "Fill frame". The focus stays per photo, saved in the library.
The window's help text now says the area stays visible when the photo fills
the frame or is cropped.
