# ADR-0016: Collages are filled and emptied one picture at a time

Date: 2026-09-30
Status: Accepted (supersedes the picture count of ADR-0015)

## Context

ADR-0015 made a collage hold 2–6 pictures, created from a selection. The
user asked for an "Add collage" action next to "Add text", for dropping
library items into a collage's pictures in the inspector (or "Add to
collage" in the library's context menu), and for removing pictures there.
A collage built up or emptied that way passes through one picture and
through none.

## Decision

- A collage holds **0–6 pictures**. Two layouts are appended to the
  catalogue: `One` (a single cell filling the frame) and `Empty` (no cells:
  only the background). "Make collage" and "Add as collage" still combine
  2–6 items.
- "Add collage" inserts an **empty collage** (project photo duration and
  transition) after the clip under the playhead; the inspector shows it as
  a drop target.
- Adding or removing a picture keeps the user's order (dropped items go
  before the cell under the pointer, the context menu appends) and picks
  the layout that crops least for that order (`Collage::best_layout`); the
  layout stays when the count does not change. Pictures already in the
  collage, audio and anything beyond six are left out, with a status line.
- New library media travel with the change: one `Batch` of an
  `InsertClips` with no clips (merges the references) and a `SetCollage`,
  one undo step.

## Consequences

- An empty collage renders as its background colour in preview and export;
  "Split into clips" is disabled for it.
- The layout picker only shows when a count has more than one layout.
