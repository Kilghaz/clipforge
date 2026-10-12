# GenerateMusicWindow (spec card)

Status: draft 2026-10-12
Implementation: `crates/app/ui/generate_music_window.slint` → `GenerateMusicWindow`, state in `GenerateState`
Screenshot scenes: `generate`, `generate-no-key`, `generate-running`,
`generate-result`, `generate-error`; Settings: `settings`, `settings-key`
Behaviour decisions: `docs/ux/decisions/generate-music.md`

## References (read, not remembered)

| Source | Page | Owns |
|---|---|---|
| NN/G | https://www.nngroup.com/articles/modal-nonmodal-dialog/ | non-modal window for minutes-long work next to the editor |
| Fluent 2 / Windows | https://learn.microsoft.com/en-us/windows/apps/design/controls/dialogs-and-flyouts/dialogs | button row, default button, Esc |
| Fluent 2 / Windows | https://learn.microsoft.com/en-us/windows/apps/design/controls/infobar | the "API key needed" message with one action |
| NN/G | https://www.nngroup.com/articles/progress-indicators/ | percent done, let users stop |
| NN/G | https://www.nngroup.com/articles/error-message-guidelines/ | what happened, how to fix it, keep the input |
| Apple HIG | https://developer.apple.com/design/human-interface-guidelines/windows | auxiliary windows; Cmd+W closes |

## Anatomy

| Element | Reference says | Ours | Status | Evidence |
|---|---|---|---|---|
| title bar | names the task | "Generate music" / "Musik erzeugen" | ✅ | app |
| missing key | InfoBar with action | warning `InfoBar`, "Open Settings…" | ✅ | `generate-no-key` |
| form | labelled fields | `Section`s, `LineEdit`, `Switch`, `ComboBox` | ✅ | `generate` |
| plan line | system status before acting | track count, length, total | ✅ | `generate` |
| privacy note + link | | caption + "ElevenLabs music terms" | ✅ | `generate` |
| progress | percent, stop | `ProgressIndicator`, "Generating track 2 of 3… 42 %", Cancel generation, caption that cancelling still uses credits for the track in progress | ✅ | `generate-running` |
| result | | `PreviewTrackRow` per track | ✅ | `generate-result` |
| error | what, why, next step | icon + message per cause, suggestion + "Use suggestion", "Your slideshow was not changed." | ✅ | `generate-error` |
| button row | fixed at the bottom, platform order | `DialogButtons` | ✅ | all scenes |

## States

| State | Reference says | Ours | Status | Evidence |
|---|---|---|---|---|
| describe | | Generate (default, disabled without key / text / clips) + Close | ✅ | `generate` |
| running | progress, stop | form disabled; Close + Cancel generation | ✅ | `generate-running` |
| result | | Add to slideshow (default) + Discard | ✅ | `generate-result` |
| failed | | form usable again, text kept | ✅ | `generate-error` |
| adding | | indeterminate progress, Close; unreadable tracks are removed, none readable → error "could not be read, nothing was added" | ✅ | `generate_view::add_decision` tests |
| closed while running | status stays visible | status line when it finishes; reopening shows the state | ✅ | manual-checks #18 |

## Metrics

| Property | Reference | Ours | Status |
|---|---|---|---|
| width | | 520 preferred, 460 min | ✅ |
| height | sized by content | fitted on open and per state, 320..760; scrolls beyond | ✅ |
| padding | dialog 24 | 24 (right 12 + 12 gutter), as Export | ✅ |

## Behaviour and keyboard

| Rule | Reference | Ours | Status | Evidence |
|---|---|---|---|---|
| non-modal | NN/G | editor stays usable | ✅ | manual-checks #18 |
| one instance | | lane, inspector and menu bring the same window back | ✅ | code |
| Esc, Cmd/Ctrl+W, title bar | Fluent Esc, Apple Cmd+W | close (hide); never cancels or discards | ✅ | keyboard.md |
| Enter | default button | Generate, or Add in the result | ✅ | keyboard.md |

## Accessibility

| Rule | Reference | Ours | Status |
|---|---|---|---|
| controls labelled | | description, model labelled; switch text | ✅ |
| live status | | progress and error texts are polite live regions | ✅ |
| contrast | | theme tokens only | ✅ |

## Wording

Verbs on buttons ("Generate", "Add to slideshow", "Discard", "Cancel
generation"); ellipsis only on "Open Settings…" and the entry points
("Generate music…"); errors without codes, each with the next step.

## Gaps

1. (nice) The description is a single-line field; long descriptions scroll
   sideways. Accepted: Enter generates, and ElevenLabs works best with short
   descriptions.
