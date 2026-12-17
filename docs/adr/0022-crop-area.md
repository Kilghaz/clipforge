# ADR-0022: Crop area per photo

Date: 2026-12-16
Status: Accepted

## Context

#32 replaces the focus point of ADR-0015 (a point and an ellipse) with a
crop area: the rectangle of a photo that is shown. A point never said what
the user wants to see, only what must not be cut, and "Fill frame" had to
guess the rest. ADR-0021 added the free transform (zoom, offset, rotation,
crop) whose base placement was the whole picture; with a crop area the base
is the area.

## Decision

- Each photo has at most one rectangle, `CropArea { x, y, width, height }`,
  in 1/10 000 of the picture as its file shows it (after the file's own
  orientation, before the library rotation fix), like `Focus`. Smallest side
  2 %. Turning the photo turns the area (`rotated`), so it survives rotation.
- It is library-owned like the rotation fix (ADR-0013) and copied into
  `MediaRef.crop` when media is added to a project. On project open the
  library's value wins, as for every library fix. `MediaRef.cleaned` (the
  cleaned copy of a photo) lives next to it and belongs to ADR-0024.
- Conversion of focus points (#32): the library converts at 16:9 when its catalogue migrates;
  project files convert on load at their own aspect (inverted for a photo
  turned by 90° or 270°): the smallest rectangle of that aspect around the
  ellipse box, scaled down and slid inside when it does not fit. Only the
  library turn counts, not a clip's own quarter turn, so such clips may show
  an area that is not frame-shaped. A focus on a media that is not a photo
  or has no known size is just dropped.
- A cleaned copy of a photo (ADR-0024) is upright and has the same size as
  the original, so the crop area applies to it unchanged.
- `Project.export_resolution` remembers the resolution last exported; it is
  the reference frame for the enlargement hint (#30).

### Geometry

`frame_placement` (render) places a picture in a target (the frame or a
collage cell):

1. Window W in picture pixels: Fit inside uses the area (the whole picture
   without one); Fill frame uses the smallest window of the target's shape
   that contains the area, centred on it and slid inside the picture (centred
   on an axis where it is larger than the picture).
2. Base B in target pixels: Fit inside scales W to fit the target, centred;
   Fill frame scales W to fill the target. Without an area B is exactly
   today's placement.
3. The free transform places B (the area is its picture).
4. Ken Burns moves inside the shown window; for Fill with an area the
   result never uncovers the target.
5. The source rectangle is composed back to fractions of the whole picture.
6. It is clamped to the picture; the destination shrinks by the same share
   on the cut sides, rotating the moved centre when the transform rotates.

So Fit inside shows the whole area with bars and nothing around it; Fill
frame grows a frame-shaped window around the area; collage cells are Fill
with the area never cut.

## Consequences

- Single Fit-inside clips whose focus was converted now look cropped to the
  area.
- `Focus` and `focus.rs` stay until the milestone's cleanup removes them.
  (Erratum: both were removed in v0.5.)
- Supersedes the focus part of ADR-0015 and amends ADR-0021 (the base of the
  transform is the crop area).
- Project files keep format version 1; the new fields are optional.
