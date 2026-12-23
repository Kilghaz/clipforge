# MusicLane (spec card)

Status: draft 2026-09-25, touched 2026-10-12 (#18 "Generate music…"), 2026-12-17 (#37 move, trim, split, crossfade; `docs/ux/decisions/song-editing.md`)
Implementation: `crates/app/ui/editor.slint` → `MusicLane` (inside `TimelineStrip`)
Gallery rows: "MusicLane (40 px): back to back with a looped repeat, each song fading in and out; a gap, an overlap with its crossfade, a trimmed song, one selected, a song past the end of the show, keyboard focus, drop marker; empty (Add music… and Generate music…), empty at 330 px (narrow window); songs but no clips"; screenshot scene `music`

## References (read, not remembered)

| Source | Page | Owns |
|---|---|---|
| NN/G | https://www.nngroup.com/articles/direct-manipulation/ | each song is a visible object on the timeline that is selected, moved and trimmed in place with a live preview |
| Premiere / Clipchamp | audio clips, edge trims, Cmd/Ctrl+B split, crossfade mark (convention) | song blocks behave like audio clips |
| Fluent 2 | https://learn.microsoft.com/en-us/windows/apps/design/controls/listview-and-gridview | selection by click, Space/Enter; focus visible |
| Primer | Empty states (DESIGN §3) | say what the area is and offer one action plus drag and drop |
| Premiere / Clipchamp | audio track under the video track (convention) | songs as blocks on the same time scale as the clips |

## Anatomy

| Element | Reference says | Ours | Status | Evidence |
|---|---|---|---|---|
| Track container | audio track under the video track | 40 px (`bar-height`) lane under the clips, `surface-pane`, `radius-m`, 1 px border | ✅ | gallery "MusicLane" |
| Song block | clip-like block per audio item, same time scale | block per placed song (`song_view::music_lane`), whole also past the end of the show, `Theme.audio` at 45 % (60 % hover, 85 % + 2 px `selection` border selected), 8 px edges with a 3 px handle on hover / selection | ✅ | `song_view` tests, gallery row 2 |
| Crossfade | crossfade mark over the overlap | 1 px X in `Theme.text` at 70 % over each overlap; the later song's title starts after it | ✅ | gallery row 2, scene `music` |
| Past the show | — (ours) | `surface-window` at 60 % from the show's end to the last song's end (silent there) | ✅ | gallery row 2 |
| Drop marker | drop indicator | 3 px `Theme.accent` line where dropped songs start | ✅ | gallery row 2 |
| Song name | label on the block | music icon 16 px + caption 11 px, elided | ✅ | gallery |
| Missing file (#43) | Spectrum Badge; `docs/ux/decisions/missing-files.md` | `warning` icon in `Theme.warning` instead of the music note, 1 px `Theme.warning` outline (selection keeps its 2 px border), tooltip and accessible name "File missing: <path>" | ✅ | gallery row "missing files", scene `music`, `a_song_with_a_missing_file_is_shown_as_missing` |
| Looped repeat | — (ours) | same block at 22 %, not selectable, from the last song's end | ✅ | gallery row 1 |
| Fades | waveform/ramp in editors | gradient to `surface-window` at 60 % towards the silent end of every fade in and fade out (ADR-0027); none where songs crossfade | ✅ | gallery rows 1–2 |
| Empty state | Primer: what + one action + drag hint | icon, "Drop songs here or", `ActionButton` "Add music…", secondary `ActionButton` "Generate music…" (#18) | ✅ | gallery row 3 |
| Empty state, narrow | nothing overlaps or truncates without ellipsis (DESIGN §5) | below 520 px the hint goes, below 400 px "Generate music…" becomes an `IconButton` with that tooltip | ✅ | gallery row 4 |
| Songs but no clips | — | caption "{n} songs play under the slideshow once it has clips" | ✅ | gallery row 4 |
| High zoom | — (renderer limit) | blocks, crossfade marks, shades, the lane background and its focus ring are drawn only from the view's left edge to its right edge plus 64 px (`viewport-x`, `viewport-width`): a clipped block 48,000 px wide rendered black. Title and edge handles stay at the song's real start and end | ✅ | gallery row 6 (clipped as by the scroll view), scene `music-zoomed`, `a_long_song_at_the_highest_zoom_draws_only_what_is_in_view` |

## States

| State | Reference says | Ours | Status | Evidence |
|---|---|---|---|---|
| default | | as above | ✅ | gallery |
| hover | Spectrum cards: hover tint | song block 60 % and edge handles; `col-resize` cursor on the edges | ✅ | |
| selected | selection colour ring + tint (DESIGN §3) | per song: 85 % fill, 2 px `selection` border | ✅ | gallery row 2 |
| focus (keyboard) | focus visible | 2 px `focus-ring` inset, only after keyboard focus | ✅ | gallery row 2 |
| drag over | drop zone tint | the strip's existing drop overlay covers the lane | ✅ | `TimelineStrip` |

## Metrics

| Property | Reference | Ours | Status |
|---|---|---|---|
| height | dense rows 40 px (Fluent command bar dense) | 40 px, blocks 32 px | ✅ |
| gap to clips | 4/8 scale | 4 px (`space-xs`) | ✅ |
| radius | cards `radius-m`, blocks `radius-s` | same | ✅ |
| icon size | 16 px | 16 px | ✅ |

## Behaviour and keyboard

| Rule | Reference | Ours | Status | Evidence |
|---|---|---|---|---|
| click selects a song, Shift ranges, Cmd/Ctrl toggles; clears clips and texts | DESIGN §3 selection | `song_pressed` → `song_selection` | ✅ | `editor_ui::songs` tests |
| both trim edges of every song can be grabbed, also where songs overlap (the selected song wins where two edges meet) | NN/G direct manipulation | `SongTrimHandles`, drawn above all blocks; the selection outline stays whole there | ✅ | `both_edges_in_an_overlap_can_be_trimmed` |
| drag moves the selected songs, edges trim; stops where a third song would join | NN/G direct manipulation | `SongDrag` + `core::music::{move_songs, trim_song}` | ✅ | `song_view`, `core::music` tests |
| snapping to clip edges, playhead, other songs; Cmd/Ctrl flips; Esc cancels | text-snapping.md | `snap_targets`, `cancel_song_drag` | ✅ | `editor_ui::songs` tests |
| Cmd/Ctrl+B / context menu / Edit menu: Split at playhead | Premiere | `split_songs_at_playhead` | ✅ | `editor_ui::songs` tests |
| Tab reaches the lane; Enter/Space selects every song | Fluent list keyboard | `lane-focus` FocusScope | ✅ | keyboard.md |
| Escape / clip click / empty lane or strip click leaves the songs | DESIGN §3 | `leave_music`, `scrub` | ✅ | manual-checks #37 |
| Delete removes the selected songs (one undo step) | undo everything | `remove_selected_songs` → `SetMusic` | ✅ | `editor_ui::songs` tests |
| dropping audio from the library adds songs; on the lane they start at the drop point | NN/G drag and drop | `insert_media_with` → `add_songs` | ✅ | `dropped_songs_start_at_the_drop_unless_three_would_play` |

## Accessibility

| Rule | Reference | Ours | Status |
|---|---|---|---|
| role | list of selectable items | lane `list`, songs `list-item` (selectable, selected state; repeats not selectable) | ✅ |
| label | name + state | "Music: {n} songs" / "Music: no songs" | ✅ |
| contrast | UI 3:1 | audio green blocks on pane; text white on 45 % green | ✅ |
| focus visible | | ring | ✅ |

## Wording

"Drop songs here or" + "Add music…" (ellipsis: opens a file picker) +
"Generate music…" (opens the Generate music window), "Music:
{} songs", "{} songs play under the slideshow once it has clips". German:
"Musik hier ablegen oder", "Musik hinzufügen…", "Musikstücke" (not "Titel",
which collides with title cards). Song menu (#37): "Split at playhead" /
"Am Abspielkopf teilen", "Remove song" / "Musikstück entfernen", "Remove {}
songs" / "{} Musikstücke entfernen".

## Gaps

None open.
