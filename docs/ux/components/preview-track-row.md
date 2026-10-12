# PreviewTrackRow (spec card)

Status: draft 2026-10-12
Implementation: `crates/app/ui/components.slint` → `PreviewTrackRow`
Gallery rows: "PreviewTrackRow (Generate music result): playing, stopped, long name, disabled"

## References (read, not remembered)

| Source | Page | Owns |
|---|---|---|
| Fluent 2 / Windows | https://learn.microsoft.com/en-us/windows/apps/design/controls/listview-and-gridview | list item with an item action, focus visible |
| Spectrum | https://spectrum.adobe.com/page/action-button/ | quiet / standard icon actions with tooltips |
| NN/G | https://www.nngroup.com/articles/visibility-system-status/ | the playing item shows that it plays |

## Anatomy

| Element | Reference says | Ours | Status | Evidence |
|---|---|---|---|---|
| leading action | item action reachable in the row | `IconButton` play / pause (standard, not quiet: listening is the task) | ✅ | gallery |
| name | primary text, elided | body text, elided | ✅ | gallery row 3 |
| length | secondary text | caption under the name | ✅ | gallery |
| trailing actions | optional | — Add / Discard act on all tracks, in the window's buttons | ➖ | |

## States

| State | Reference says | Ours | Status | Evidence |
|---|---|---|---|---|
| default (stopped) | | play icon, tooltip "Listen" | ✅ | gallery row 2 |
| playing | show state | pause icon, tooltip "Stop" | ✅ | gallery row 1 |
| hover / pressed / focus | owned by the button | `IconButton` states | ✅ | `icon-button.md` |
| disabled | dimmed, no action | `enabled: false` dims the button | ✅ | gallery row 4 |

## Metrics

| Property | Reference | Ours | Status |
|---|---|---|---|
| height | dense list 40 px | `bar-height` (40) | ✅ |
| spacing | 4/8 scale | 8 between button and text | ✅ |
| icon size | 16 / 20 | `IconButton` default | ✅ |
| type | body + caption | `font-body`, `font-caption` | ✅ |

## Behaviour and keyboard

| Rule | Reference | Ours | Status | Evidence |
|---|---|---|---|---|
| Tab reaches the action, Enter / Space toggles | Fluent button | `IconButton` | ✅ | manual-checks #18 |
| one track plays at a time | NN/G status | the controller stops the previous one and the timeline | ✅ | `editor_ui/generate.rs` |
| playback ends by itself | | the row goes back to "play" at the end of the file | ✅ | `poll_generate` |

## Accessibility

| Rule | Reference | Ours | Status |
|---|---|---|---|
| role | list item | `accessible-role: list-item` | ✅ |
| label | name + length | "name, 4:00" | ✅ |
| action label | tooltip / name | "Listen" / "Stop" | ✅ |
| contrast | text 4.5:1 | `text` / `text-secondary` on pane | ✅ |

## Wording

"Listen" / "Stop" (German "Anhören" / "Stopp"). Names are file names
derived from the description.

## Gaps

None open.
