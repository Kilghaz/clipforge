# CollageSlots (spec card)

Status: draft 2026-09-30 (planned, not implemented)
Implementation: `crates/app/ui/editor.slint` → `CollageSlots` (planned, collage inspector)
Gallery rows: to be added ("CollageSlots 2 / 4 pictures: default, keyboard focus, picked up, drop highlight, disabled")

## References (read, not remembered)

| Source | Page | Owns |
|---|---|---|
| NN/G | https://www.nngroup.com/articles/drag-drop/ | signifiers and cursor ("Use the platform's standard cursor for moving"), grabbed-item feedback (outline / contrasting colour / shadow / ghost), active drop zone signifier, ~100 ms move animation, "at least 1cm x 1cm of unused space for dragging", keyboard: tab to the item, grab with Space |
| NN/G | https://www.nngroup.com/articles/direct-manipulation/ | visible objects, immediate visible feedback, reversible actions; DM fails motor/vision-impaired users, so offer keyboard alternatives |
| Fluent 2 / Windows | https://learn.microsoft.com/en-us/windows/apps/design/input/drag-and-drop (redirects to the develop page) | drag UI shows the operation and can carry a caption set by the target; "be specific about what's draggable"; move vs copy; press-and-hold 500 ms rule for touch + context menu |
| Fluent 2 / Windows | https://learn.microsoft.com/en-us/windows/apps/design/controls/listview-and-gridview | GridView for image-first collections; single selection by Space / click; Ctrl+arrows move focus independent of selection |
| Fluent 2 / Windows | https://learn.microsoft.com/en-us/windows/apps/design/input/keyboard-interactions | one tab stop for a tile grid, arrow keys move spatially, Home / End, Space invokes, Enter = Space for grid items, Esc cancels transient UI, focus visual border, no cycling |
| Spectrum | https://react-spectrum.adobe.com/react-spectrum/dnd.html | drop positions (`on` an item for swap), operations (move / copy / link / cancel), keyboard drag: Enter or Space starts, arrows cycle targets, Enter drops, Esc cancels; drag preview follows the pointer; screen-reader instructions on the drag affordance |
| Spectrum | https://react-spectrum.adobe.com/react-spectrum/DropZone.html | drop target and hover states, "replace" message when dropping on a filled target, label or `aria-label` required |

## Anatomy

| Element | Reference says | Ours (planned) | Status | Evidence |
|---|---|---|---|---|
| canvas | NN/G DM: continuous representation of the object | 264 px wide mini canvas of the chosen layout at the project aspect ratio | ⏳ planned | |
| slot cell | Fluent GridView item, image as focal point | cell filled with the thumbnail of the assigned photo / video (cover crop) | ⏳ planned | |
| slot number badge | — (ours) | small number badge per cell, top left | ⏳ planned | |
| grab handle / signifier | NN/G: handle icon or cursor change signals draggability | no handle; the whole cell is the drag source; hover tint | ⏳ planned | |
| cursor | NN/G: platform standard move cursor | — not specified | ⏳ planned (decide: `MouseCursor.grab` / `move`) | |
| picked-up indicator | NN/G: outline or contrasting colour on the grabbed object | accent ring on the picked slot | ⏳ planned | |
| instruction caption | Fluent drag UI caption; Spectrum announced instructions | caption "Click another slot to swap" while a slot is picked | ⏳ planned | |
| drag preview / ghost | Spectrum: preview follows the pointer; NN/G: translucent ghost or elevation | — not specified; only the drop highlight is planned | ⏳ planned (see summary) | |
| drop highlight | NN/G: "clearly indicate … when the drop zone is active"; Spectrum DropZone hover state | `drop-target` highlight on the slot under the pointer | ⏳ planned | |
| "replace" message on a filled target | Spectrum DropZone `replaceMessage` | — caption covers it ("swap") | ➖ every slot is filled; swap is the only operation | |
| operation | Spectrum / Fluent: move, copy, link | swap only (a symmetric move) | ⏳ planned | |
| settle animation | NN/G: ~100 ms move towards the new location | — not specified | ⏳ planned (decide) | |

## States

| State | Reference says | Ours (planned) | Status | Evidence |
|---|---|---|---|---|
| default | | thumbnails with badges | ⏳ planned | |
| hover | NN/G: hover signals grab-ability | hover tint on the cell | ⏳ planned | |
| focus (keyboard) | Fluent focus visual border | focus ring on the focused slot while the canvas has focus | ⏳ planned | |
| picked up | NN/G grabbed feedback | accent ring + caption | ⏳ planned | |
| picked up + focus on another slot | Spectrum keyboard drag: target highlighted as arrows move | accent ring on the picked slot and focus ring on the target | ⏳ planned | |
| dragging over a slot | NN/G, Spectrum DropZone | drop highlight | ⏳ planned | |
| dragging outside any slot | Spectrum: drop becomes `cancel` | no highlight; release cancels | ⏳ planned | |
| thumbnail loading / missing | — | placeholder in the cell (as library cells) | ⏳ planned | |
| disabled | | 40 % opacity, no input | ⏳ planned | |

## Metrics

| Property | Reference | Ours (planned) | Status |
|---|---|---|---|
| canvas width | — | 264 px (inspector column) | ⏳ planned |
| drag space per target | NN/G: at least 1 cm × 1 cm (≈ 38 px at 96 dpi) | 4-cell grid in 16:9 ≈ 130 × 72 px ✅; 9-cell or thin portrait strips can fall under 38 px | ⏳ planned (check the smallest layout) |
| ring width | — | 2 px accent / focus ring | ⏳ planned |
| badge | DESIGN §2 caption 11 px | caption size number | ⏳ planned |

## Behaviour and keyboard

| Rule | Reference | Ours (planned) | Status | Evidence (test / manual check) |
|---|---|---|---|---|
| click to pick up, click another slot to swap | NN/G DM: physical, reversible; keyboard/click alternative to dragging | click picks, second click swaps | ⏳ planned | |
| cancel pick | Fluent: Esc cancels transient UI; Spectrum: Esc cancels drag | click the picked slot again or Esc | ⏳ planned | |
| drag onto another slot swaps | NN/G, Fluent, Spectrum `on` drop | drag with drop highlight, release swaps | ⏳ planned | |
| drag threshold before a drag starts | Fluent: press-and-pan (500 ms applies to touch + context menu) | — not specified; needed so a click is not a drag | ⏳ planned (decide px threshold) | |
| Esc during a drag | Spectrum: Esc cancels | — not specified | ⏳ planned (decide) | |
| one tab stop | Fluent keyboard: tile grid = single tab stop | canvas `FocusScope` | ⏳ planned | |
| arrow keys move focus | Fluent: arrows move spatially; row-major wrap at row ends in homogeneous grids; no cycling | arrows move a focus ring between slots | ⏳ planned (define order for non-uniform layouts, e.g. "Big left") | |
| Home / End | Fluent GridView | — not planned | ⏳ planned (decide: first / last slot) | |
| Space / Enter picks, then swaps | Fluent: Space selects, Enter = Space for grid items; Spectrum: Enter/Space starts, Enter drops | Space / Enter picks, second press on another slot swaps | ⏳ planned | |
| one undo step per swap | NN/G DM reversible; DESIGN §3 | `SwapCollageSlots` command | ⏳ planned | |
| immediate feedback | NN/G DM; DESIGN §3 100 ms | cells re-render and the preview updates at once | ⏳ planned | |
| pick state cleared on selection change | — | picked slot dropped when the clip or layout changes | ⏳ planned | |

## Accessibility

| Rule | Reference | Ours (planned) | Status |
|---|---|---|---|
| role | Fluent GridView items | group + one item per slot | ⏳ planned |
| label per slot | Spectrum DropZone: label or `aria-label` required | "Slot 2: IMG_1234.jpg" | ⏳ planned |
| picked state announced | Spectrum: instructions announced on the drag affordance | picked state in the slot's accessible description ("picked, choose another slot to swap") | ⏳ planned |
| keyboard-only completion | NN/G DM accessibility; NN/G drag-drop keyboard grab | full pick/swap by keyboard | ⏳ planned |
| colour not the only cue | | ring + caption + number badge | ⏳ planned |
| focus visible | Fluent focus visual | `focus-ring` | ⏳ planned |

## Wording

"Click another slot to swap" (caption), "Slot {n}: {file}" (accessible label),
sentence case, German entries in the `.po`. Consider "Press Esc to cancel"
as the second half of the caption.

## Gaps

To be filled after implementation.

Status legend: ✅ matches · ❌ gap · ➖ deliberately omitted (reason given) ·
🔒 owned by the Slint style, accepted · ⏳ planned, not built yet.
