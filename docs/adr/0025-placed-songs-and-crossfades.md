# ADR-0025: Songs are placed on the music lane and crossfade where they overlap

Date: 2026-12-17
Status: Accepted (fade rule superseded by ADR-0027)

## Context

Until #37 the music was a playlist: songs played back to back from the
start of the show, the whole list looped, and the end of the show cut and
faded the last song. Users want to move a song to a different time, cut
the parts of a song they do not like and let two songs blend. The model has
to stay simple enough that preview and export agree sample for sample, that
every edit is one `SetMusic` undo step, and that projects saved before keep
sounding the same.

## Decision

- **Model.** `Song` gains `start` (timeline time), `source_in` and
  `source_out` (the part of the file that plays; `None` = to the end), all
  with serde defaults. A song plays `source_out.min(file length) - source_in`;
  an unknown file length still counts as zero, as before. Files from before
  (songs without `start`) get back-to-back starts on load
  (`persist.rs`), so they sound unchanged; trims past the end of a file that
  got shorter are cut back on load so the project still opens.
- **Rules (`validate_music`).** Times are within `MAX_SPAN`, `source_out >
  source_in`, trims lie inside the file where its length is known, and no
  three songs play at once (half-open intervals: songs that only touch do
  not overlap). Songs may start after the end of the show; they stay in the
  project and are silent.
- **What plays (`song_spans`).** The songs where they sit; gaps are silent.
  Where two songs overlap the music crossfades with equal power across the
  whole overlap (`sin` / `cos` ramps per song, so the summed power stays
  constant). A song lying entirely inside another crosses over to the inner
  song across the first half of the inner song and back to the outer song
  across its second half; the lane still draws one X over the whole
  overlap, so the mark shows where both play, not the shape of the two
  fades. Crossfades belong to *runs*:
  pieces of one file that follow each other seamlessly (same file, the next
  piece starts where the last ended, in time and in the file) count as one
  song, so "Split at playhead" never changes the sound, also inside a
  crossfade.
- **Loop and end.** Looping repeats the whole arrangement (first song's
  start to last song's end, gaps, trims and crossfades included), starting
  at the last song's end. The end of the show cuts everything. The playlist
  fade in starts at the first song's start; the fade out ends where the
  music ends (the show's end, or the last song's end without a loop).
  "Fit slideshow to music" fits the show to the end of the last song.
- **Mixer.** `export::audio::Mixer` makes one voice per span; its gain is
  the `MusicEnvelope` (volume, fades, ducking) times the span's own
  crossfade (`SongSpan::crossfade_at`). Voice lengths come from the end time
  so pieces of a split song share a sample boundary. Preview (`player`) and
  export (`write_mix`) both run this mixer.
- **Editing.** Pure helpers in `core::music` (`move_songs`, `trim_song`,
  `split_songs`, `add_songs`) clamp every gesture: a dragged song stops at
  the point where a third song would join, edges stop at the file's own
  start and end and at `Music::MIN_SONG_LENGTH`, and nothing starts before
  zero. The app wraps each result in one `SetMusic`.

## Consequences

- Old projects open back to back and sound the same; files written now
  carry `start` (and trims), which older builds ignore (they play the songs
  back to back again).
- At most two songs at once keeps the mixer and the lane simple (one
  crossfade at a time, two rows of meaning in a 40 px lane) and rules out a
  muddy three-song mix; the gesture clamp makes the rule felt, not reported.
- Per-song fades, volume envelopes and the sound of video clips stay out of
  scope; a later ADR can add per-song gain on top of the crossfades.
- Very short songs under a very long looped show are capped at 100 000
  spans (a runaway guard, far beyond real use).
