# TextLane (spec card)

Status: draft 2026-09-25
Implementation: `crates/app/ui/editor.slint` → `TextLane` (inside `TimelineStrip`, above the clips)
Gallery rows: "TextLane (28 px rows): texts, a selected one, overlaps stacked into a second row; empty lane with the double-click hint"

## References (read, not remembered)

| Source | Page | Owns |
|---|---|---|
| NN/G | https://www.nngroup.com/articles/direct-manipulation/ | move and trim in place with continuous feedback; reversible |
| Fluent 2 | keyboard interactions (M3 card) | Delete removes, Escape cancels a drag, Shift / Ctrl-click extend the selection |
| Premiere / Clipchamp | text track above the video track (convention) | texts as timeline items with their own start and length |

## Anatomy

| Element | Reference says | Ours | Status | Evidence |
|---|---|---|---|---|
| Track | track above video | `surface-pane` lane, `radius-m`, 1 px border, 28 px per row, up to 3 rows | ✅ | gallery "TextLane" |
| Text block | item on the time scale | x from `x_at_time` (same scale as clips), min 24 px, `Theme.text-track` at 45 % (60 % hover, 85 % selected) | ✅ | `text_blocks_follow_the_strip_scale` |
| Label | first line + type icon | `text_t` icon 16 px + caption 11 px, elided | ✅ | gallery |
| Overlap rows | — (ours) | greedy rows so no text hides another | ✅ | `text_rows_stack_overlapping_items` |
| Trim edges | edge handles like clip trim | 8 px hit areas, 3 px bar shown on hover / selection | ✅ | gallery row 1 |
| Empty hint | Primer empty states | "Double-click to add text" with the icon | ✅ | gallery row 2 |

## States

| State | Reference says | Ours | Status | Evidence |
|---|---|---|---|---|
| default / hover / selected | selection ring (DESIGN §3) | tint steps + 2 px `selection` border | ✅ | gallery |
| dragging | live | block and preview follow; committed on release | ✅ | manual-checks M5 |
| drop target (gallery block over a text) | NN/G drag and drop: highlight the target | `drop-target` tint + 2 px accent border on every text the drop restyles | ✅ | gallery ("July 2024"), manual-checks "Text gallery (#16)" |

## Behaviour and keyboard

| Rule | Reference | Ours | Status | Evidence |
|---|---|---|---|---|
| click selects, Shift/Ctrl/Cmd-click extends | DESIGN §3 | `text-lane-pressed` → `select_text` | ✅ | manual-checks M5 |
| drag moves in time, edges trim (≥ 0.2 s), one undo step | NN/G | `lane_drag` + `SetTexts` on release | ✅ | `lane_drag_moves_and_trims_with_a_minimum_length` |
| texts keep their lane (`TextItem.lane`); a drag stops at neighbours in the lane; dragging up / down changes lane when the selection fits | decision note `timeline-editing-2.md` | `clamp_lane_drag`, `shift_lanes` | ✅ | `text_view` tests, scene `timeline-gaps` |
| right-click → `lane-menu`: "Add text here" on empty space; "Move to lane above / below" (disabled without room), "Copy text style", "Paste text style" (disabled until one is copied) and "Remove text" on a text (selected first) | Fluent context menus | `text_lane_context`, `text_lane_add_here`, `text_lane_shift` | ✅ | `right_clicks_on_the_text_lane_name_the_text_or_the_lane` |
| "Add text here" takes the start and end of the clip under the pointer, else of the clip whose edge is closest within 48 px, else 4 s from the pointer | efficiency | `text_view::clip_near`, `on_clip` | ✅ | `a_new_text_starts_and_ends_with_the_clip_it_is_put_on` |
| double-click empty space adds a text that starts and ends with the clip there (4 s over a gap) | efficiency | `text-lane-double-clicked`, `text_view::on_clip` | ✅ | `a_new_text_starts_and_ends_with_the_clip_it_is_put_on` |
| double-click a block edits it in place | | `preview-text-double-clicked` | ✅ | |
| Delete removes, Escape cancels a drag | Fluent | `delete_selected`, `cancel_text_drag` | ✅ | keyboard.md |
| the lane under the pointer comes from the lane area (row position), not from the block | #11 | `lane_from_row`, callbacks report `(pointer y - lane area top) / row height` | ✅ | `the_text_lane_reports_rows_from_the_lane_area_not_the_block` |
| a body drag reaches at most one lane below the last lane the other texts use (drag and "Move to lane below") | #11 | `reach_limit`, `LaneDrag::step`, `Inner::lane_shift` | ✅ | `a_single_text_dragged_down_and_back_shows_at_most_two_rows` |
| rows stay stable while dragging (no row closes under the pointer) | #11 | `LaneDrag::rows` in `sync_texts` | ✅ | `a_single_text_dragged_down_and_back_shows_at_most_two_rows` |
| empty lanes close in the same undo step and on load | #11 | `compact_lanes`, `compact_after` | ✅ | `compact_lanes_closes_a_gap_in_the_middle`, `removing_the_only_text_of_a_middle_lane_closes_the_gap`, `lane_gaps_are_closed_on_load` |
| the drag ends when the project changes (apply, undo, redo); the release afterwards changes nothing | #11 | `retain_text_selection` drops `text_drag`; drag holds `TextId`s | ✅ | `changes_by_id_finds_texts_after_their_positions_moved`, manual-checks "Text lanes while dragging (#11)" |
| snapping: a drag or trim lines a text edge up with a photo or video edge (start and end of every clip), within 8 px at any zoom, nearest wins; the other trim edge stays | Spectrum / Fluent snapping (edge guide), NN/G direct manipulation | `snap_lane_dt`, `clip_edges`, `Inner::text_lane_dragged` | ✅ | `a_moved_text_snaps_its_start_to_a_near_clip_edge`, `a_trimmed_end_snaps`, `the_snap_distance_is_eight_pixels_at_any_zoom`, `far_zoomed_out_the_nearest_edge_wins` |
| a group snaps on the nearest edge of any selected text, spacing kept | | `snap_lane_dt` over all originals | ✅ | `a_group_snaps_on_the_nearest_edge_of_any_text_and_keeps_spacing` |
| snapping off (toolbar, View > Snapping, S): whole-frame moves and trims, no guide; Cmd (macOS) / Ctrl (Windows) held during a drag inverts it for that drag | #7 | `whole_frames`, `invert_snap` | ✅ | `without_snapping_the_delta_is_whole_frames`, manual-checks "Text snapping (#7)" |
| guide: `Theme.guide` 1 px line across the timeline while an edge sits exactly on a clip edge after clamping; hidden when moved away, on release and on Esc | #7 | `guide_holds`, `show_snap_guide` | ✅ | `guide_holds_only_when_an_edge_lies_on_it`, `a_snapped_move_then_clamped_by_a_neighbour_shows_no_guide`, `snapping.png` |
| one undo step per drag, Esc restores | NN/G | `text_released`, `cancel_text_drag` | ✅ | manual-checks "Text snapping (#7)" |
| Tab reaches the lane; ←/→ move the focus between texts in time order (playhead follows); Enter / Space selects, Enter again edits in place | DESIGN §3 (everything by keyboard), Fluent list keyboard | `text-focus` FocusScope, `text_nav`, `text_lane_activate`; 2 px `focus-ring` on the focused block | ✅ | `keyboard_moves_between_texts_in_time_order`, gallery focus row |

## Accessibility

| Rule | Reference | Ours | Status |
|---|---|---|---|
| role | list / list items, selectable | `list`, `list-item` with selected state | ✅ |
| label | the text | first line | ✅ |

## Gaps

None open (keyboard access added 2026-09-25).
