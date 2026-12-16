# ADR-0015: Collage clips and focus points

Date: 2026-09-30
Status: Accepted; picture count superseded by ADR-0016 (0–6 pictures); focus part superseded by ADR-0022

## Context

Users want several photos or videos on screen at once: a collage element on
the timeline that behaves like any other clip (duration, transitions, move,
trim, undo). Its cells rarely have the shape of the pictures in them, so
pictures are cropped hard; a centre crop cuts faces and subjects. The user
asked for focus points: a point and an ellipse around the important part
of a photo, set once in the library and reused by every project.

## Decision

- **A collage is a clip source**, `ClipSource::Collage { duration, collage }`
  with `Collage { layout, slots, background, spacing }`. `slots[i]` is the
  media shown in cell `i` of the layout, so reassigning pictures is a
  reorder of `slots`. `Clip::media` stays `MediaId::NONE`; everything that
  asks which media a clip uses goes through `Clip::media_ids` / `Clip::uses`
  (pruning, validation, the "used" badge, HDR detection, export readers).
- **Layouts are a fixed catalogue** (`CollageLayout`, 17 layouts for 2–6
  pictures) of cells on a 600 × 600 grid of the frame. Serialised names are
  stable and only appended. `Collage::arrange` picks the layout and slot
  order that crop least for the pictures' aspect ratios when a collage is
  made; the user can change both. Cells get equal gaps (`CollageSpacing`)
  on a title-card background colour.
- **Videos in a collage** play from their start and without sound; the
  collage never lasts longer than its shortest video
  (`Project::collage_limit`, enforced by `validate`, `InsertClips`,
  `SetPhotoDuration`, `SetCollage` and the trim gesture). The audio mixer
  only ever mixes `ClipSource::Video`, so collages are silent by
  construction. A collage with a video renders every export frame; one of
  photos only is rendered once.
- **One new command**, `SetCollage { index, collage }` (layout, slots,
  background, spacing; shortens the duration to the shortest video).
  Making and splitting collages are `Batch`es of `RemoveClips` and
  `InsertClips`, one undo step each.
- **Focus points live in the library catalogue** (schema v3:
  `focus_x/y/rx/ry`, 1/10 000 units) and reach projects on
  `MediaRef::focus`, exactly like the rotation fix of ADR-0013 (the
  library's fix hook applies an `UpdateMedia`). The centre is a fraction of
  the picture as the file shows it (before the user's rotation fix); the
  radii are fractions of the shorter side, so equal radii are a circle and
  a quarter turn only swaps them. `Focus::rotated` maps a focus onto a
  turned picture.
- **Smart crop** (`focus::crop_window`): the window of the cell's shape is
  centred on the focus and slid back inside the picture; when the ellipse
  does not fit, the window grows (up to the whole picture) so the marked
  area is never cut, and the cell background shows beside the picture.
  Without a focus it is the old centre crop. Both compositors use the same
  functions (`layout::picture_rect`, `layout::cell_rect`); "Fill frame" on
  a single clip follows the focus too, and a Ken Burns camera is clamped so
  it never pulls such a picture off its edge.

## Consequences

- Old projects and libraries load unchanged (new fields default, the
  migration only adds nullable columns). Projects with collages do not open
  in older builds (unknown clip source), which is acceptable for a
  personal-use app without released versions.
- The GPU compositor draws a collage as one scissored quad per cell into the
  clip's target, so transitions between collages and other clips work
  unchanged. More draws per frame: the uniform ring grew to 64 slots.
- Export keeps as many ffmpeg readers and decoded stills as the two busiest
  neighbouring clips need (`sources::reader_limit`), at least the old 4 / 8.
- Collages are not nested and hold no text, motion or per-cell trims; a
  cell's video always starts at 0. Those would be new decisions.
