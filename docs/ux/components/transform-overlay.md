# TransformOverlay (spec card)

Status: draft 2026-12-01
Implementation: `crates/app/ui/transform_overlay.slint` → `TransformOverlay`
Gallery rows: "TransformOverlay: turned 12°, cropped, guides on; identity", "TransformOverlay: cell mode"

## References (read, not remembered)

| Source | Page | Owns |
|---|---|---|
| Spectrum | https://spectrum.adobe.com/ | on-canvas transform handles: corner zoom, edge crop, rotate knob |
| Fluent 2 | https://fluent2.microsoft.design/ | focus and keyboard behaviour of custom controls |
| NN/G | https://www.nngroup.com/articles/direct-manipulation/ | continuous representation while dragging; keyboard alternative; reversible |
| ClipForge | `docs/ux/components/text-overlay.md` | handle look, sizes and colours reused |

## Anatomy

| Element | Reference says | Ours | Status | Evidence |
|---|---|---|---|---|
| Frame box | the picture the handles sit on | `pic-w = min(width, height * frame-aspect)`, centred, like `TextOverlay`; a point `(fx, fy)` is at `pic + f * pic-size`; the part outside the frame is not dimmed | ✅ | gallery |
| Outline | shows the visible part | closed path through `corners`, 1 px `Theme.selection` over a 3 px `Theme.shadow` stroke (contrast on light photos) | ✅ | gallery |
| Cell outline | which picture the handles belong to (#34) | only when `view.cell-mode`: 1 px `Theme.selection` `Rectangle` border at `cell-x/y/w/h` (frame fractions); nothing is clipped in the overlay, the renderer clips the picture | ✅ | gallery row "cell mode", scene `collage-cell-transform` |
| Handles | grab points | 8 squares (corners, edge midpoints), 8 px, `Theme.text` fill, 1 px selection border, turned by `view.angle` | ✅ | gallery |
| Rotate knob | rotation | 10 px `Theme.text` circle at `knob`, 1 px line to the top edge midpoint | ✅ | gallery |
| Guides | alignment feedback | 1 px `Theme.guide` line (as the text snap guides) through the frame centre while `guide-x` / `guide-y` | ✅ | gallery |

## States

| State | Ours | Status |
|---|---|---|
| idle / dragging | same drawing; the view comes from Rust on every move | ✅ |
| focused | keyboard focus is on the handles (`focus-handles()`); no extra ring, the outline is the indicator | ✅ |

## Input

| Rule | Ours | Status |
|---|---|---|
| Pointer | one full-size `TouchArea`: down / move while pressed / up become `pointer(kind, fx, fy, no-snap)` in frame fractions; no hit testing here (Rust decides) | ✅ |
| No-snap | Cmd (macOS) / Ctrl (elsewhere) held; moves use the modifiers of the last pointer event | ✅ |
| Cursor | default; a per-handle cursor is out of scope (Slint has no hit testing) | ✅ |

## Keyboard

| Key | Ours |
|---|---|
| arrows | `nudge(dx, dy, shift)`, Shift = big step |
| Esc, Return | `leave()` |
| anything else | rejected |

## Accessibility

| Rule | Ours | Status |
|---|---|---|
| role / label | role image, label "Picture transform handles" | ✅ |
| description | "Drag to move. Drag a corner to zoom, an edge to crop, the round handle to rotate. Arrow keys move it." | ✅ |
| keyboard path without a pointer | arrows move, the inspector edits every value (#27) | ✅ |

## Gaps

Wiring (#27, #33): the overlay sits above `TextOverlay` in the monitor and
fills the whole preview panel (hit area = whole panel in transform mode); the
frame box is the centred frame inside (panel - 2 * `margin`) times
`monitor-zoom`, and outline and handles are drawn beyond it (no clip). It
exists only while `EditorState.transform-mode` is on. It takes the focus when it
appears (`focus-handles()`); `leave()` turns the mode off and returns the focus
to the timeline strip. The editor page repeats arrows, Esc and Return when
the focus is elsewhere in the editor. Pointer fractions stay relative to the
frame box and may be below 0 or above 1. Rust widens the hit tolerance to
`HIT_TOLERANCE / monitor-zoom`.
