# InfoBar (spec card)

Status: draft 2026-09-29
Implementation: `crates/app/ui/components.slint` → `InfoBar`
Usages: crash recovery under the editor toolbar (`editor.slint`); damaged library in the library panel (`library.slint`, always stacked); missing files in the clip inspector (`editor.slint`, stacked, not closable, `message-lines: 4` for a path; #43)
Gallery rows: "InfoBar: warning with action and close (crash recovery), …"

## References (read, not remembered)

| Source | Page | Owns |
|---|---|---|
| Fluent 2 / Windows | https://learn.microsoft.com/en-us/windows/apps/design/controls/infobar | inline app-state message; severities (default / success / warning / error) with icon and text; title, message, action button, close button; stays until closed; wraps when it does not fit; 20 px icon |
| Spectrum | https://react-spectrum.adobe.com/react-spectrum/InlineAlert.html | in-line alert anatomy (icon, heading, content), variants |
| NN/G | https://www.nngroup.com/articles/error-message-guidelines/ | say what happened and what to do, in plain words |

## Anatomy / states

| Element | Reference says | Ours | Status | Evidence |
|---|---|---|---|---|
| severity icon | preset per severity, 20 px | info / checkmark / warning / error circle, 20 px, tone colour | ✅ | gallery |
| background | preset tone, readable | tone at 14 % over the surface, 1 px tone border, radius M | ✅ | gallery |
| title | bold, short | body semibold | ✅ | gallery |
| message | regular, wraps | body, word-wrap; stacked: room for `message-lines` lines (default 3) | ✅ | gallery (long message, missing file path) |
| action button | optional | `ActionButton` right of the message | ✅ | gallery |
| close button | default on, "X" | quiet `IconButton`, tooltip "Close"; `closable: false` hides it | ✅ | gallery |
| meaning by colour only | forbidden | title and message always carry the meaning | ✅ | |
| enter / exit motion | no flashing | appears once at start, closes on click | ✅ | |

## Metrics

| Property | Reference | Ours | Status |
|---|---|---|---|
| height | one line when it fits | 32 px controls + 4 px padding = 40 px on one line | ✅ |
| padding | | 12 left, 4 right / top / bottom | ✅ |
| spacing | | 8 | ✅ |

## Behaviour and keyboard

| Rule | Reference | Ours | Status | Evidence |
|---|---|---|---|---|
| takes layout space, no overlay | Fluent | a row in the editor column | ✅ | scene `recovered` |
| buttons reachable by keyboard | | `ActionButton` and `IconButton` are focusable | ✅ | |

## Accessibility

| Rule | Reference | Ours | Status |
|---|---|---|---|
| announced when it appears | Fluent sets assistive settings per severity | group labelled by the title, message as description, `accessible-live-region: polite` | ✅ |
