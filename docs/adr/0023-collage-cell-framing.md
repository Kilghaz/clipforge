# ADR-0023: Collage cell framing

Date: 2026-12-17
Status: Accepted

## Context

#34: pictures in a collage (ADR-0015) could only be placed by the layout and
a focus point. Users want to turn a single cell, zoom and move a picture
inside its cell, and keep what they framed when they make a collage from
clips or split it again. Old project files (v0.4) must load unchanged, and
every edit must be one undo step. Extends ADR-0015 and ADR-0021; uses the
crop area of ADR-0022.

## Decision

- A collage stores `framing: Vec<CellFraming>`, parallel to `slots`.
  `CellFraming { turn: Quarter, transform: Transform }`; `PLAIN` is no turn
  and the identity transform. Missing entries are PLAIN, trailing PLAIN
  entries are trimmed, and neither PLAIN nor an empty `framing` is written,
  so a v0.4 file loads with empty framing and saves byte-identical.
- The cell is the frame for the ADR-0021 units (offset in cell fractions,
  zoom about the cell centre). Geometry is
  `frame_placement(target = cell, Fit::Cover, crop area turned by library
  turn + cell turn, cell transform, NO_CAMERA)`, drawn clipped to the cell.
  Layout uses each picture's shown shape (after both turns).
- "Make collage" copies each clip's `rotate` and, for photos, its `transform`
  into its cell. "Split" copies them back. Ken Burns and Fit are dropped by
  making a collage and not restored by splitting.
- Cell Rotate left/right turns only that cell; the library rotation fix keeps
  its own value. A cell transform mode edits the cell's transform.
- Videos in a cell can only be turned (quarter turns), so a non-identity
  transform on a video cell is invalid.
- Every framing edit goes through `Command::SetCollage`, one undo step each;
  `check_collage` rejects framing longer than the slots, an invalid
  transform, and a transform on a video cell.

## Consequences

- Old projects need no migration. Helpers (`framing_of`, `set_framing`,
  `swap_framing`, `remove_framing`, `normalise_framing`) keep the vector
  consistent when cells are swapped, removed or the layout changes.
- Rendering (cells clipped to their rectangle), make/split and the cell
  transform mode follow in later subtasks.
