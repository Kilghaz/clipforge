# Text block gallery: behaviour decisions (2026-10, #16)

User task: pick a ready-made title or caption with its look and animation
and put it on the timeline in one step, or give texts already there the same
look, without setting font, style, position and motion by hand.

Sources: NN/G "Drag and drop" (ghost, drop target highlight, keyboard
alternative), Spectrum "Tabs" (quiet tabs, arrows switch at once), Fluent
"SelectorBar" (switching views inside a pane), Spectrum "Card" (quiet) and
Fluent "GridView" (tile selection, focus visual), NN/G bulk actions (count in
the action), Clipchamp's text panel (the product model the ticket names).

Decisions:

- The library pane gets two tabs, **Media** and **Texts** (`PaneTabs`), in
  the header row where the title "Library" was. One tab stop; ← / → (and
  Home / End) switch at once (Spectrum automatic activation); click switches.
  The tab is session state (`Shell.library-tab`), not saved.
- The Texts tab shows one scrolling grid of blocks under category headings
  (Titles, Captions, Lower thirds, Credits, Effects). Tiles are 16:9 previews
  on a neutral mid-grey picture (pixel data) so white and dark text both
  read, with the block's name below. Columns follow the pane width (tiles at
  least 116 px wide, two columns in the narrowest pane). Text smaller than
  96 pt is drawn at 96 pt in the tile so captions can be read; the text
  added to the timeline has the block's real size.
- **Preview:** every tile shows a still frame (the block fully shown). The
  tile under the pointer, else the keyboard-focused tile, plays its enter,
  a short hold and its exit in a loop. Frames are drawn on a worker thread
  (rule 4); stills render once per language and are cached.
- **Selection:** one block at a time (single select; the gallery is a
  palette, not a set of items to bulk-edit). Click selects, arrows move the
  selection (selection follows focus), Home / End to the first / last.
  Selecting a block never changes the timeline selection, so "Apply" can
  use both.
- **Add:** double-click or Enter adds the block at the playhead (at 0 past
  the end of the show) in the first free text lane, selected, playhead
  inside it. One `InsertTexts` = one undo step. The text gets the block's
  sample wording in the UI language, look, position, enter / exit and
  default length; it is a copy (later edits never touch the block).
- **Drag:** press and move past the drag threshold starts a drag with the
  ghost (block name, text icon). Over the timeline the ghost turns accent.
  - Over a text: that text (if unselected) or the whole selection (if it is
    selected) is outlined as the drop target and the ghost says
    "Apply to N texts". Dropping restyles them (below).
  - Elsewhere over the strip: the ghost says "Add text"; dropping inserts
    the block with the start and end of the clip under the pointer (v0.7).
    Over a gap it keeps its length and starts under the pointer (snapped to
    clip edges when snapping is on, else whole frames). It goes in the
    text lane under the pointer if free there, else the first free lane.
  - Outside the strip: nothing happens on release. Esc cancels the drag.
- **Apply:** "Apply to N texts" (button in the gallery header, enabled with
  a block and at least one text selected) and a drop on a text replace font,
  size, bold / italic / underline, colour, alignment, box, shadow, enter and
  exit (kind and duration), position and width. Wording, start, length,
  lane and clip anchor stay. One `SetTexts` = one undo step; texts that
  already match are left out.
- Feedback: selection and hover within a frame; the first still frames
  appear within a few hundred ms (a tile shows its name over the grey
  until then). No progress needed.
- Empty / error: the list is built in, never empty. A tile whose frame
  cannot be drawn stays grey with its name.
- Wording: tab names "Media", "Texts"; button "Apply to 1 text" /
  "Apply to {} texts", disabled "Apply to selection"; ghost "Add text";
  block names are nouns in sentence case ("Big title"). All `@tr()` with
  German entries; block names and samples live in `Strings.text-blocks`
  (rule 7), in the order of `clipforge_core::text_preset::presets()`.
- Platform: same on Windows and macOS.
- Screenshot scene: `texts` (Texts tab, one tile hovered mid-animation, one
  selected) plus gallery rows for `PaneTabs` and `TextBlockTile`.

Components: `PaneTabs` (new), `TextBlockTile` (new), `ActionButton`,
`SectionLabel` for headings, drag ghost (label variant), `TextLane` (drop
target outline).

View-model tests (`crates/app/src/text_gallery.rs`, core `text_preset`):
at least 15 presets in all five categories with bundled fonts only;
`block_to_text_takes_the_look`; `apply_keeps_wording_timing_lane_anchor`;
`apply_takes_look_position_animations`; `insert_is_one_undo_step`;
`apply_to_selection_is_one_undo_step`; `drop_on_unselected_text_restyles_it_alone`;
`drop_on_selected_text_restyles_the_selection`; `drop_on_free_lane_uses_it`;
`drop_on_taken_lane_uses_first_free`; `added_text_is_independent`;
`preview_loop_and_still_times`; `strings_match_the_presets`.
