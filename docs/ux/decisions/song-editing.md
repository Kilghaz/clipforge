# Moving and cutting songs on the music lane: behaviour decisions (2026-12, #37)

User task: place each song where it should play in the slideshow, cut away
the parts of a song that do not fit, and let one song blend into the next,
without leaving the timeline.

Sources: Premiere Pro and Clipchamp audio tracks (blocks on the time
scale, edge trims, Cmd/Ctrl+B "split at playhead", the crossfade mark),
NN/G "Direct manipulation" (move and trim in place, live preview),
DESIGN.md §3 (selection model, one undo step, Escape cancels), and the text
lane decisions this mirrors (`text-snapping.md`, `m5b-text-track.md`).
Model and sound: ADR-0025.

Decisions:

- **Selection.** A click on a song selects it; Shift-click selects the range
  in time order from the last picked song; Cmd/Ctrl-click adds or (on
  release, without a drag) removes it, as on the text lane. Songs are
  exclusive with clips and texts. The inspector shows the playlist settings
  whenever songs are selected. A click on empty lane space moves the
  playhead and leaves the songs; Enter or Space on the focused lane selects
  every song (the keyboard path to the inspector); Escape clears.
- **Move.** Dragging a song body moves the selected songs together, also
  past the end of the show (they stay, silent, and the lane shades them).
  Nothing starts before zero. When a move would make three songs play at
  once, the songs stop at that point (no error, no dialog).
- **Trim.** The 8 px edges of a song trim its start or end (cursor
  `col-resize`, a 3 px handle on hover or selection, as on texts). A trim
  never goes beyond the song's own start or end, never below 0.2 s, and
  stops where a third song would join.
- **Snapping.** With snapping on, a moved or trimmed edge snaps within 8 px
  to photo and video edges, the playhead and the edges of the other songs;
  Cmd/Ctrl while dragging flips snapping for that drag; without snapping
  times fall on whole frames. The pink guide shows only while the edge
  really sits on the target.
- **Overlap.** Two overlapping songs crossfade across the whole overlap;
  the lane marks the overlap with an X (Premiere's crossfade mark). The
  later song is drawn on top. A song lying entirely inside another crosses
  over to it in the first half of the inner song and back in the second
  half, while the lane draws one X over the whole overlap (the mark says
  where both play, not how the two fades are shaped).
- **Fades (v0.7, ADR-0027).** Fade in and Fade out apply to every song, except
  at an end where it crossfades; the lane darkens towards the silent end.
- **Split.** Cmd/Ctrl+B, "Split at playhead" in a song's context menu and in
  the Edit menu cut the selected songs under the playhead, else every song
  under the playhead, into two songs that play on seamlessly. The menu items
  are disabled when no song is under the playhead.
- **Remove.** Delete / Backspace and "Remove song" ("Remove {n} songs") in
  the song menu remove only the selected songs. The inspector rows keep
  their Remove button; Move up / Move down are gone (order is time now) and
  the rows follow the timeline.
- **Add.** "Add music…" and drops elsewhere put new songs after the last
  song. Audio dropped on the music lane starts at the drop point (an accent
  marker on the lane shows where); if that would make three songs play at
  once, the songs go after the last song instead.
- **Loop.** Repeats of the arrangement (from the last song's end) are
  dimmed and not selectable; a press on them moves the playhead.
- **Undo and feedback.** Each move, trim, split or remove is one
  `SetMusic` undo step; the lane updates live during a drag; Escape puts the
  songs back where they were.

Components reused: the text lane's block anatomy (body, 8 px edges, focus),
`ContextMenuArea` + `MenuItem`, the `Theme.guide` snap line, the clip drop
marker style (`Theme.accent`, 3 px). New: the crossfade X (a 1 px `Path` in
`Theme.text` at 70 %).
