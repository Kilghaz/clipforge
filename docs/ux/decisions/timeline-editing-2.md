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
- **Revision (user feedback, same day): timeline gestures never move
  other clips.** The first version still rippled in places (trims next to
  a crossfade, transition drags, reorders); the user rejected that: "if
  adjusting crossfaded clips leads to a gap, users just have to deal with
  it", and "Remove gaps" tidies up afterwards.
- Model: `Clip.offset` — `None` = attached, overlapping by its transition
  (new clips, old projects, after "Remove gaps"); `Some(t)` = placed by
  hand relative to the previous clip's end (negative overlaps, 0 touches,
  positive leaves a gap). The transition plays over whatever overlap there
  is; without one it fades in from black. Overlaps stay at most half of
  either clip, so never more than two clips show at once.
- The strip is the time scale: no minimum clip width any more (a short
  clip drawn wider than its time made trims below that width push later
  clips). Zoom in to work on short clips; trim handles shrink to a third of
  a narrow clip.
- Photos and colour cards get trim handles like videos (minimum 0.5 s).
- Trimming moves only the dragged edge; the neighbours stay. Next to a
  crossfade the overlap (and so the transition) gets shorter, or becomes a
  touch or a gap. Extending into a neighbour stops at half of either clip;
  a video stops at its source.
- The transition line (end of the overlay) is the previous clip's end:
  dragging it lengthens or shortens that clip and the overlap follows
  (at least 0.1 s); nothing moves. For a fade in from black it changes only
  the fade time (up to half the clip). Live, one undo step, Esc cancels.
- Dragging a clip moves it in place; dragging one of several selected
  clips moves all of them together. The drag stops at a neighbour (half
  overlap) or the start of the show instead of pushing.
- Reordering (user feedback: "impossible to move past other items"): once
  the pointer passes the middle of a clip outside the dragged ones, the
  clips stop moving in place and the insert marker shows where they will
  go; dropping reorders there (one undo step). The moved clips attach to
  their new neighbours (overlap = their transition); the hole they leave
  closes up and later clips shift, as a reorder must. Alt/Option-drag
  reorders from the start.
- "Remove gaps" attaches the clips between the first and last selected
  one again (overlap = transition); later clips move up (one undo step).
- The inspector keeps its bulk behaviour: a new photo duration or
  transition time ripples, as a typed value always did; setting a
  transition re-attaches clips that touch or overlap their neighbour.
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
