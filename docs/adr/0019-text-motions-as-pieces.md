# ADR-0019: Text motions draw pieces of the block image

Date: 2026-10-12
Status: Accepted

## Context

Ticket #16 adds Clipchamp-style text animations: whole-block motions
(pop, bounce, drop, rise, zoom out, spin, stretch, blur, flicker, glitch)
and letter / word / line motions (typewriter, letter by letter, letter pop,
word by word, line by line). Until now a text was one cached RGBA image of
its block, drawn by both compositors as one rectangle with an opacity and a
clip (`text_draw` → rect, alpha, clip). The new motions need rotation,
blur, colour-channel splits and moving parts of the block, and preview
(either renderer) and export must show the same picture. `render` has no
IO, threads or state, so every motion must be a pure function of the item
and the time.

## Decision

- `text_draw(item, image, t)` returns a `TextDraw`: a list of
  `TextPiece`s (a source rectangle of the block image, a destination
  rectangle, a clockwise rotation around its centre, an opacity, a clip),
  an optional `TextEffect` and an optional `BoxDraw`. Old motions give one
  whole-image piece with exactly the values they had before (pinned by a
  test against a copy of the old code), so earlier projects look the same.
- Letter / word / line motions cut the block image into cells that cover
  it exactly: one band per laid-out line (from parley's line metrics), split
  at grapheme-cluster advances. `TextImage.lines` carries these cells. A
  unit (letter, word or line) starts after the one before, spread over the
  animation; units in place are merged into one piece, hidden ones left out.
- Effects that change pixels (blur, glitch) are computed on the CPU from
  the block image into a padded image (`apply_effect`), cached by the
  `TextRenderer` per (image, effect), and drawn by both compositors like
  any block image. Effect parameters are integers (blur radius in pixels,
  glitch step and shift) so equal moments reuse one image. Glitch and
  flicker patterns come from a fixed hash of the step, never from a random
  source.
- A text with a background box also keeps a glyph-only layer and the box
  rectangle (`TextImage.backdrop`). Letter / word / line motions draw the
  box as a solid fill that fades in, then the moving glyph pieces, so the
  box does not break apart with the letters.
- The GPU quad uniform gains a sub-rectangle (`uv`) and a rotation
  (`xf`); pieces are rasterised by pixel centres on both renderers. The
  uniform ring grows from 64 to 1024 slots so a frame can hold one draw per
  moving letter (moving units are bounded by the stagger window).
- Exits are entrances played backwards (the exit progress runs from 1 to
  0), so a typewriter exit erases from the end.

## Consequences

- One drawing model for all text motions on both renderers; the parity
  test covers every new motion while it plays.
- Blur and glitch cost a CPU pass per distinct effect step and a texture
  upload on the GPU; the cache keeps eight effect images per renderer.
- Boxed texts keep a second image in memory (the glyph layer).
- Rotated pieces have hard (not antialiased) edges, like rotated clips.
- New motions are added in `text_motion.rs` as a curve over the progress;
  anything that needs pixel changes goes through `TextEffect`.
