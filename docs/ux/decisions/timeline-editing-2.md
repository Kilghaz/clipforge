# Timeline editing, round 2 — behaviour decisions (2026-09-29)

The user wants to edit directly on the timeline: fixed text lanes, context
menus, trim photos and transitions by dragging, and clips placed with gaps
so that moving and trimming happen in place.

References: NN/G "Direct manipulation", "Contextual menus" (right-click
shows actions for what is under the pointer; the item under the pointer
joins the selection first; every menu action also exists elsewhere),
Fluent "Menus and context menus" (short verb-first labels, disabled rather
than hidden when temporarily unavailable, separators between groups),
Premiere / Final Cut conventions for gaps, ripple and trim handles.

## Decisions agreed with the user

- Gaps show **black** with silence (music keeps playing).
- A clip right after a gap with a transition **transitions from black**
  (like the first clip of the show). Removing the gap makes it a transition
  from the previous clip again.
- Text lanes: texts can be **moved to the lane above / below** (context
  menu, or by dragging up / down). Upper lanes are drawn on top.
- Texts in one lane **never overlap**: a dragged text stops at its
  neighbours.

## Text track

- A text keeps its lane when dragged along the track; lanes are stored in
  the project (`TextItem.lane`, 0 = top, at most 8). Older projects get the
  rows they showed before.
- Dragging a text up or down moves it (and the rest of the selection) to
  another lane if all of them fit there; otherwise they stay.
- New texts (Cmd/Ctrl+T, double-click, context menu) go to the first lane
  that is free for them.
- Context menu on empty track space: "Add text here" (at the pointer time,
  in the lane under the pointer if free). On a text: "Move to lane above",
  "Move to lane below" (disabled when there is no room), separator,
  "Remove text". A right-click on an unselected text selects it first; the
  lane moves apply to the selection.

## Video / image track

- Context menu on a clip: "Select all", "Remove from timeline" (the
  selection; a right-click on an unselected clip selects it first), and
  "Remove gaps" when more than one clip is selected and there is a gap
  between them. On empty track space: "Select all".
- Photos get trim handles like videos: dragging an edge changes the photo's
  duration (minimum 0.5 s).
- The transition line (the overlap marker at a clip's start) can be
  dragged: it sets that clip's transition time, 0.1 s to the length the
  neighbours allow (half of each clip; half of the clip after a gap);
  Esc cancels like trimming. While dragging, only the line follows the
  pointer; the clips reflow on release (the overlap end is the previous
  clip's end, so moving the clips live would pull the line away from the
  pointer). The line is draggable when the overlay is at least 20 px wide,
  so the start trim handle stays reachable; zoom in for short ones. After
  a gap the overlay shows the fade in from black.
- Gaps: every clip has a gap before it (0 = touching, the default; older
  projects have none). Trimming happens in place: trimming the start of a
  clip grows its gap, trimming the end grows the next clip's gap, so the
  neighbours do not move. Extending an edge first uses up the gap; with no
  gap left it pushes the later clips (ripple), as before.
  Exception, to avoid jumps: a clip that transitions in from its
  neighbour (touching, overlap > 0) is attached. Trimming its start, or
  the end of the clip before it, ripples as before and keeps the
  transition. A gap appears only by moving the clip away (it detaches once
  it has moved past the overlap), or next to cuts and existing gaps.
- Dragging a single clip within its own free space (between the end of
  the clip before and the start of the clip after, when that one has a
  gap) moves it in place; the next clip stays put. Dragging it further, or
  dragging several clips, reorders as before (insert marker). Esc cancels
  a drag.
- "Remove gaps" sets the gaps between the selected clips to 0; later clips
  move up by the same amount (one undo step).
- Removing a clip closes up the space as before (ripple delete).
- Undo: each gesture and menu action is one undo step.

## Feedback, keyboard, wording

- Handles show on hover (6 px, `col-resize` cursor); the transition line
  shows a 3 px handle and its time while dragging (status line).
- The context menus repeat existing actions: Select all (Cmd/Ctrl+A),
  Remove (Delete), Add text (Cmd/Ctrl+T); the Menu key opens them where
  Slint supports it.
- German: "Text hier hinzufügen", "In die Spur darüber", "In die Spur
  darunter", "Text entfernen", and the existing "Alle auswählen", "Aus Zeitleiste
  entfernen"; new "Lücken entfernen".
- Scenes: `timeline-gaps` (a gap, a transition from black, trim handles on
  a photo), `text` (lanes).

## Tests first

- core: lanes (`lane_free`, `first_free_lane`, `assign_lanes`,
  `paint_order`), gaps in placements / total duration / `frame_at`, the
  gap command and its inverse, remove-gaps, transition from black at a gap
- app `text_view`: `clamp_lane_drag`, `shift_lanes`, `new_text_at`
- app `editor_view`: in-place trim (start grows own gap, end grows next
  gap, extension ripples), photo trim, transition drag clamp, move into a
  gap
- interaction tests: right-click menus open with the right items; a lane
  drag keeps the lane
