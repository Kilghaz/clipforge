# ADR-0027: Every song fades in and out at its own ends

Date: 2026-12-23
Status: Accepted (supersedes the fade rule in "Loop and end" of ADR-0025)

## Context

ADR-0025 kept the playlist's fades when songs became movable: one fade in at
the start of the first song and one fade out where the music ends. With songs
placed freely, a song that starts or ends in the middle of the show cut in and
out hard, and the Fades settings looked broken: only the end of the show
faded.

## Decision

- The two fade lengths stay settings of the music track. They apply to every
  song: a fade in at its start and a fade out at its end, also in the repeats
  of a looped arrangement and between songs that only touch.
- Where a song crossfades with another one, the crossfade replaces the fade
  at that end.
- Fades belong to runs (ADR-0025): the pieces of a split song fade only at the
  outer ends of the whole, so a split still never changes the sound.
- The end of the show counts as the end of every song it cuts.
- Fades that do not fit into a song share it in proportion to their lengths.
- `SongSpan` carries its `EdgeFades`; `SongSpan::level_at` is crossfades times
  fades. `MusicEnvelope` keeps volume and ducking only. Preview and export run
  the same mixer, and the music lane draws the same ranges.

## Consequences

- Projects with songs back to back now dip between songs (3 s fade out by
  default). Overlapping the songs, or a fade of 0 s, avoids it.
- Fade lengths per song stay out of scope.
