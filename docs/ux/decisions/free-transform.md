# Free transform of photo clips (#27)

Behaviour decisions for the inspector part first, then the monitor part
below.

## Inspector (Framing section)

- Values (zoom %, horizontal and vertical position %, rotation, crop % per
  edge) are shown and editable only with exactly one photo clip selected.
- Typing a value commits on Enter and on focus loss: one `SetTransform`, one
  undo step. Comma or point as decimal separator, optional `%` or `°`.
  Values are clamped; unreadable text puts the old value back.
- "Reset transform" is offered when any selected clip is a photo (also with
  several clips selected) and enabled when one of them has a free transform.
  One undo step; fit and crop area stay.
- Switching Fit inside / Fill frame keeps the transform. "Rotate 90°" adds to
  the free angle.
- The "Transform" toggle (`Icons.crop`, primary look while on, text "Done")
  switches transform mode for the monitor. It is refused without exactly one
  photo target and switches off by itself when the selection stops being one
  photo clip, when playback starts and when the project changes.

## Monitor (#27)

Transform mode shows `TransformOverlay` above the picture while exactly one
photo clip is selected and "Transform" is on (monitor bar or inspector).

- Entering: if the playhead is outside the clip's own span, it jumps to the
  clip's middle. The overlay takes the keyboard focus; leaving gives it back
  to the timeline strip.
- While on, the monitor draws the clip without its Ken Burns motion (so the
  handles match the picture); the motion is back after leaving.
- Drag: the picture moves, a corner zooms (aspect kept), an edge crops, the
  round knob turns. Snaps: centre and edges to the frame, angle to 0/90
  degrees; Cmd (macOS) / Ctrl (Windows) turns snapping off. A snapped centre
  shows a guide until release.
- Preview: the drag is a live override of the clip in the preview project
  (the text-drag pattern); on release one `SetTransform`, nothing when
  unchanged. Nudge: one `SetTransform` per key press (Shift = 10 times).
- A press outside every handle and the picture does nothing (no selection
  change). The text overlay is beneath and does not react in this mode.
- Leaving: Esc, Return, the toggle, starting playback, another selection,
  another project. Leaving during a drag drops the drag.
- Hit tolerance 2.5 % of the frame height (about 8 px on the monitor). At
  monitor zoom z (fraction of Fit, 0.1..=1.0) it is divided by z, so it stays
  about 8 px on screen.
- The overlay takes pointer input on the whole monitor panel, so every drawn
  handle (also beyond the frame, in the margin, or the rotate knob) can be
  grabbed. Outline and handles are drawn beyond the frame edge. The monitor
  never zooms on its own (#33).
