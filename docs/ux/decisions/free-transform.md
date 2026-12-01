# Free transform of photo clips (#27)

Behaviour decisions for the inspector part (ST-09). ST-13 adds the monitor
part below.

## Inspector (Framing section)

- Values (zoom %, horizontal and vertical position %, rotation, crop % per
  edge) are shown and editable only with exactly one photo clip selected.
- Typing a value commits on Enter and on focus loss: one `SetTransform`, one
  undo step. Comma or point as decimal separator, optional `%` or `°`.
  Values are clamped; unreadable text puts the old value back.
- "Reset transform" is offered when any selected clip is a photo (also with
  several clips selected) and enabled when one of them has a free transform.
  One undo step; fit and focus point stay.
- Switching Fit inside / Fill frame keeps the transform. "Rotate 90°" adds to
  the free angle.
- The "Transform" toggle (`Icons.crop`, primary look while on, text "Done")
  switches transform mode for the monitor. It is refused without exactly one
  photo target and switches off by itself when the selection stops being one
  photo clip, when playback starts and when the project changes.

## Monitor (ST-13)

To be written by ST-13: handles, drag, nudge keys, leaving the mode.
