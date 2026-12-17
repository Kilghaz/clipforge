# ADR-0021: Free transform placement of photo clips

Supersedes the single-destination-rectangle statement of ADR-0010 for photo clips.

Date: 2026-12-01
Status: Accepted

Amended by ADR-0022, ADR-0023.

## Context

Ticket #27 asks for a free transform per clip: zoom, move, turn by any angle
and crop, for photos only. The Ken Burns camera stays on top, and whatever
the picture does not cover is black.

Until now a photo's placement was one axis-aligned destination rectangle
(ADR-0010: fit, rotation and the Ken Burns camera are the quad's rectangle),
and docs/PLAN.md said "Ken Burns and fit are a single affine transform per
clip". A free angle and a crop do not fit an axis-aligned rectangle: the
visible part of the picture is a turned, cropped quad. ADR-0015 keeps the
focus point per photo (library data) and, for Fill frame, clamps the camera
so the picture covers the frame; a user who zooms out or turns a picture
wants the black that clamp forbids.

## Decision

**Model.** `Clip.transform` (`clipforge_core::transform::Transform`) holds
integer fixed point values, so `Clip` stays `Eq + Hash` and files are exact:
zoom 10 % to 1000 % (10 000 = 100 %, relative to the chosen framing: 100 % =
Fit inside or Fill frame), offset x/y within +-200 % of the frame width and
height, angle +-180 degrees (1/100 degree, clockwise) and a `Crop` per edge
(1/10 000 of the picture, each pair at most 95 %). The field is serde-
defaulted and skipped when it is the identity, so old files load and files
without transforms are unchanged: no `PROJECT_FORMAT_VERSION` bump.
`Project::validate` rejects out-of-range values and any transform on a clip
that is not a photo. Collage cells and videos ignore transforms.

**Order of application.** Fit rectangle of the whole picture; crop in the
space of the picture as shown; zoom about the picture centre; turn about the
picture centre; offset in frame fractions; Ken Burns camera about the frame
centre. Crop edges refer to the picture as shown, after the clip's and the
library's quarter turns. Quarter turns apply to the source first, the free
angle on top. A later Rotate 90 does not turn the stored crop values.

**One geometry.** `Transform::place(base, frame)` returns a `Placement`: the
visible part `dst` (axis-aligned, before turning), `src` (that part as
fractions of the picture) and `rotation` about the centre of `dst`.
`with_camera` applies the Ken Burns camera on top and is bit-exact with
`RectF::zoomed` for the identity. Invalid input is clamped. The function is
pure `f64` in `clipforge_core::transform` and is the only place that knows
the geometry. The CPU compositor (`draw_placed`: bilinear, turned edges
aliased), the GPU compositor (a quad with uv rectangle and rotation, within
the existing CPU/GPU tolerance), the timeline card and the monitor overlay
all call it.

**Untouched path.** Only `clip.is_photo() && !transform.is_identity()` takes
the new path; every other clip renders exactly as before, bit for bit. The
Fill-frame focus clamp of the camera does not apply to transformed clips
(black is allowed). The focus point itself stays per photo (ADR-0015).

**Editing.** One command, `Command::SetTransform { entries }`, one value per
clip. A typed value, a drag, a nudge and Reset of several clips are one undo
step each. The monitor edits without Ken Burns, so the handles sit on the
still picture.

## Consequences

Easier: any framing of a photo, and one geometry for every output, so
preview, export, timeline card and overlay cannot drift apart.

Harder: sampling a turned, cropped quad costs more on the CPU at export;
the GPU quad needs uv and a turn; cache keys for rendered stills and cards
include the transform.

To remember: the crop does not follow a later Rotate 90; collage cells and
videos ignore transforms; `Project::validate` rejects transforms on
non-photos; "cover, rotation and Ken Burns are one destination rectangle"
(ADR-0010) and "single affine transform per clip" (PLAN.md) now hold only
for clips without a transform.
