# TextBlockTile (spec card)

Status: audited 2026-10-13
Implementation: `crates/app/ui/text_gallery.slint` → `TextBlockTile`
Gallery rows: "PaneTabs (library header) … TextBlockTile (160 px) …" in `crates/app/ui/gallery.slint`; app scenes `texts`, `narrow-texts`

## References (read, not remembered)

| Source | Page | Owns |
|---|---|---|
| Fluent 2 / Windows | https://learn.microsoft.com/en-us/windows/apps/design/controls/item-containers-templates | grid item states: hover, pressed, selected, focus visual |
| Spectrum | https://react-spectrum.adobe.com/react-spectrum/Tabs.html (pane), Card (quiet) as for the library cell | tile anatomy, picture first |
| NN/G | https://www.nngroup.com/articles/drag-drop/ | drag source, ghost, drop target |

## Anatomy

| Element | Reference says | Ours | Status | Evidence |
|---|---|---|---|---|
| preview | GridView items are image-focused | 16:9 picture of the block drawn by the real text renderer over a neutral grey ramp | ✅ | scene `texts` |
| title | text around the image | block name under the picture, 11 px, elided | ✅ | gallery (long name) |
| placeholder | — | text icon until the picture arrives | ✅ | gallery (no picture yet) |
| grab handle | NN/G: show where to grab | the whole tile is the handle; grab cursor on hover | ✅ | code |

## States

| State | Reference says | Ours | Status | Evidence |
|---|---|---|---|---|
| default | transparent | transparent | ✅ | gallery |
| hover | light rectangle below the content | `hover-tint`; the tile plays its animation | ✅ | interaction test (`play 0`) |
| pressed | pressed background | — selection follows at once on press | ➖ | the press selects; no separate pressed tint (as the library cell) |
| selected | Overlay style: coloured border (GridView) | `selection-tint` + 2 px `selection` border | ✅ | gallery |
| focus (keyboard) | high-visibility focus visual on top | 2 px `focus-ring` outside the selection border | ✅ | gallery |
| dragging | NN/G: ghost | window ghost with text icon and "Add text" / "Apply to N texts" | ✅ | manual-checks |

## Metrics

| Property | Reference | Ours | Status |
|---|---|---|---|
| width | uniform grid | ≥ 116 px, columns fill the pane (2 at 280–380 px, 3 from ~420 px) | ✅ |
| padding / gaps | Spectrum 4/8 | 4 inside, 8 between tiles | ✅ |
| radius | cards 6, picture 4 | `radius-m`, `radius-s` | ✅ |

## Behaviour and keyboard

| Rule | Reference | Ours | Status | Evidence |
|---|---|---|---|---|
| click selects (single selection) | Fluent | `pressed` → `TextGalleryState.selected` | ✅ | interaction test |
| arrows move the selection, Home / End; ↑ ↓ keep the column across headings | Fluent GridView | grid `FocusScope`, `text_gallery::vertical_neighbour` | ✅ | interaction test, keyboard.md |
| Enter / double-click invoke | Fluent | `activate` (add at the playhead) | ✅ | interaction test |
| keyboard alternative to drag | NN/G | Enter adds; "Apply to N texts" restyles | ✅ | |
| Esc cancels a drag | DESIGN §3 | `cancel-drag` | ✅ | manual-checks |

## Accessibility

| Rule | Reference | Ours | Status |
|---|---|---|---|
| role | list item in a list | `list-item` in a `list` ("Text blocks") | ✅ |
| label | name | block name | ✅ |
| contrast | white and dark text on the picture | grey ramp 100–124: white ≥ 4.6:1, ink ≥ 4:1 at the middle | ✅ |
| focus visible | yes | ring | ✅ |

## Gaps

None.
