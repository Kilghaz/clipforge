# PaneTabs (spec card)

Status: audited 2026-10-13
Implementation: `crates/app/ui/components.slint` → `PaneTabs`
Gallery rows: "PaneTabs (library header) …" in `crates/app/ui/gallery.slint`

## References (read, not remembered)

| Source | Page | Owns |
|---|---|---|
| Fluent 2 / Windows | https://learn.microsoft.com/en-us/windows/apps/design/controls/selector-bar | switching a few views of one pane, keyboard |
| Spectrum | https://react-spectrum.adobe.com/react-spectrum/Tabs.html | anatomy (quiet tabs), automatic activation |

## Anatomy

| Element | Reference says | Ours | Status | Evidence |
|---|---|---|---|---|
| tab label | Fluent: text recommended, icon optional; Spectrum: text, optional icon | text only, 16 px (pane-title size) | ✅ | gallery |
| selection indicator | Fluent: line under the selected item (accent); Spectrum quiet: neutral line | 2 px `Theme.text` line under the label | ✅ | gallery; neutral as Spectrum (owns editor visuals), accent stays reserved for actions |
| tab list label | Spectrum: `aria-label` on the list | `label` → accessible name ("Library") | ✅ | |
| collapse into a picker when narrow | Spectrum | — two short tabs always fit 280 px | ➖ | scene `narrow-texts` |

## States

| State | Reference says | Ours | Status | Evidence |
|---|---|---|---|---|
| default | secondary text | `text-secondary`, regular | ✅ | gallery |
| hover | text brightens | `Theme.text` | ✅ | code |
| selected | primary text + indicator | `Theme.text`, semibold, line | ✅ | gallery |
| focus (keyboard) | focus visual on the selected tab | 2 px `focus-ring` around the selected tab | ✅ | gallery row 2 (`show-focus`) |
| disabled | Spectrum `isDisabled` | — no use case | ➖ | |

## Metrics

| Property | Reference | Ours | Status |
|---|---|---|---|
| height | control height | `Theme.control-height` (32) inside the 48 px header `Bar` | ✅ |
| spacing between tabs | Spectrum regular density | `space-xl` (24) | ✅ |
| type size / weight | pane title | 16, semibold when selected | ✅ |

## Behaviour and keyboard

| Rule | Reference | Ours | Status | Evidence |
|---|---|---|---|---|
| one tab stop for the list | Fluent SelectorBar, Spectrum | one `FocusScope` | ✅ | code |
| ← / → select the neighbour and switch at once | Spectrum automatic activation; Fluent "left and right navigation" raises SelectionChanged | `select(i ± 1)` | ✅ | keyboard.md |
| Home / End | — | first / last | ✅ | keyboard.md |
| click selects | both | `TouchArea` → `select` | ✅ | `the_texts_tab_shows_the_gallery_and_its_tiles_add_play_and_drag` |

## Accessibility

| Rule | Reference | Ours | Status |
|---|---|---|---|
| role | tab list / tab | `tab-list`, `tab` with index and selected state | ✅ |
| label | visible text | label = text | ✅ |
| contrast | text 4.5:1 | `text-secondary` on `surface-pane` as elsewhere | ✅ |
| focus visible | yes | ring | ✅ |

## Wording

"Media", "Texts" (nouns, sentence case); German "Medien", "Texte".

## Gaps

None.
