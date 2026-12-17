# CollageSlots (spec card)

Status: reviewed 2026-09-30
Implementation: `crates/app/ui/editor.slint` → `CollageSlots`, used in the inspector `Section` "Collage" (`if EditorState.has-collage-target`); drop hit-test in Rust: `crates/app/src/editor_view.rs` (`cell_at`, `cell_fractions`), `crates/app/src/editor_ui/collage.rs` (`collage_drop`)
Gallery rows: two `CollageSlots` (3 pictures with a video badge and a missing thumbnail; 2 pictures in a portrait project) inside the row "CollageLayoutPicker: three layouts with the name below; selected, keyboard-free / disabled; portrait project" (`crates/app/ui/gallery.slint`). Picked, hover, keyboard focus and drop highlight have no gallery state.

## References (read, not remembered)

| Source | Page | Owns |
|---|---|---|
| NN/G | https://www.nngroup.com/articles/drag-drop/ | signifiers and cursor ("Use the platform's standard cursor for moving"), grabbed-item feedback (outline / contrasting colour / shadow / ghost), active drop zone signifier, ~100 ms move animation, "at least 1cm x 1cm of unused space for dragging", keyboard: tab to the item, grab with Space |
| NN/G | https://www.nngroup.com/articles/direct-manipulation/ | visible objects, immediate visible feedback, reversible actions; DM fails motor/vision-impaired users, so offer keyboard alternatives |
| Fluent 2 / Windows | https://learn.microsoft.com/en-us/windows/apps/design/input/drag-and-drop (redirects to the develop page) | drag UI shows the operation and can carry a caption set by the target; "be specific about what's draggable"; move vs copy; press-and-hold 500 ms rule for touch + context menu |
| Fluent 2 / Windows | https://learn.microsoft.com/en-us/windows/apps/design/controls/listview-and-gridview | GridView for image-first collections; single selection by Space / click; Ctrl+arrows move focus independent of selection |
| Fluent 2 / Windows | https://learn.microsoft.com/en-us/windows/apps/design/controls/context-menus-and-flyouts | context menu on right-click and on the Menu key / Shift+F10; commands in the menu also reachable elsewhere; disable instead of hide |
| NN/G | https://www.nngroup.com/articles/contextual-menus/ | menu holds the object's actions, labels as elsewhere, a visible alternative exists (the × button) |
| Fluent 2 / Windows | https://learn.microsoft.com/en-us/windows/apps/design/input/keyboard-interactions | one tab stop for a tile grid, arrow keys move spatially, Home / End, Space invokes, Enter = Space for grid items, Esc cancels transient UI, focus visual border, no cycling |
| Spectrum | https://react-spectrum.adobe.com/react-spectrum/dnd.html | drop positions (`on` an item for swap), operations (move / copy / link / cancel), keyboard drag: Enter or Space starts, arrows cycle targets, Enter drops, Esc cancels; drag preview follows the pointer; screen-reader instructions on the drag affordance |
| Spectrum | https://react-spectrum.adobe.com/react-spectrum/DropZone.html | drop target and hover states, "replace" message when dropping on a filled target, label or `aria-label` required |

## Anatomy

| Element | Reference says | Ours | Status | Evidence |
|---|---|---|---|---|
| canvas | NN/G DM: continuous representation of the object | `Rectangle` the width of the inspector column (264 px), height = width / project aspect, `radius-m`, collage background colour, cells at the layout's fractions | ✅ | gallery row; `editor.slint` `CollageSlots` |
| slot cell | Fluent GridView item, image as focal point | assigned photo / video thumbnail showing the section the view model computed (`crop`: crop area, framing, rotation; source clip in thumbnail pixels, placed and turned about its centre, clipped by the cell); no crop set = `image-fit: cover`. The 90/270 turn is drawn by `transform-rotation` and is not visible in the software-rendered screenshots (the app uses femtovg). | ✅ | gallery row (cropped, turned 90 degrees) |
| slot number badge | — (ours) | caption-size number on `badge-backdrop`, top left, 16 px high | ✅ | gallery row |
| video badge | — (ours) | video icon on `badge-backdrop`, top right, video cells only | ✅ | gallery row (second picture) |
| grab handle / signifier | NN/G: handle icon or cursor change signals draggability | no handle; whole cell is the drag source; hover tint and pointer cursor | ✅ | `cell-touch` |
| cursor | NN/G: platform standard move cursor | `pointer` at rest, `grabbing` during a drag (not the platform move cursor) | ✅ accepted deviation | Gaps |
| picked-up indicator | NN/G: outline or contrasting colour on the grabbed object | 3 px `selection` border on the picked cell | ✅ | `root.picked == i` |
| instruction caption | Fluent drag UI caption; Spectrum announced instructions | `Caption` below the canvas in the inspector: "Click a picture, then another, to swap them. You can also drag one onto another." / "Click another picture to swap them, or the same one to put it back." | ✅ | `editor.slint` next to `CollageSlots` |
| drag preview / ghost | Spectrum: preview follows the pointer; NN/G: translucent ghost or elevation | 48 × 36 px thumbnail with 2 px `selection` border and drop shadow follows the pointer; the source cell dims to 40 % | ✅ | `editor.slint` ghost `Rectangle` |
| drop highlight | NN/G: indicate when the drop zone is active; Spectrum DropZone hover state | `drop-target` tint plus 3 px `selection` border on the cell under the pointer (not the source) | ✅ | `slot.drop-over` |
| "replace" message on a filled target | Spectrum DropZone `replaceMessage` | every cell is filled; swap is the only operation, the caption says "swap" | ➖ swap is a symmetric move | |
| operation | Spectrum / Fluent: move, copy, link | swap only | ✅ | `collage_cells_swap_and_layouts_change_in_place` |
| settle animation | NN/G: ~100 ms move towards the new location | none, cells re-render at once | ❌ | Gaps |
| remove button per cell | NN/G: no hidden actions | 24 px × (quiet `IconButton` on the badge backdrop), top right, always visible; tooltip "Remove from collage", accessible "Remove picture {n} from the collage" | ✅ | gallery row, `collage_cells_swap_on_two_clicks_and_on_a_drag` |
| drop target for library items | Spectrum DropZone: highlight while an acceptable drag is over it | `drop-hover`: accent 2 px border + drop tint over the canvas; the drag ghost turns accent | ✅ | gallery row, scene `collage-empty` |
| picture menu | Fluent context menu; NN/G: same labels as the library | native `ContextMenuArea` (inspector only, `menu-enabled`): Crop area… (disabled for videos), Rotate left, Rotate right (turn only this cell, not the picture in the library or other clips; #34), Transform (cell transform mode; disabled for videos; #34), Tags (check items, New tag…), Show in library, Show in folder, Remove from collage; acts on that picture only | ✅ | `a_right_click_on_a_collage_picture_focuses_it_and_asks_for_its_menu` |
| empty state | Primer empty states | 1 px border, collage icon, "Drop photos or videos here", the caption names the context menu path | ✅ | scene `collage-empty`, gallery row |

## States

| State | Reference says | Ours | Status | Evidence |
|---|---|---|---|---|
| default | | thumbnails with badges | ✅ | gallery row |
| hover | NN/G: hover signals grab-ability | `hover-tint` over the cell | ✅ | `cell-touch.has-hover` |
| focus (keyboard) | Fluent focus visual border | 2 px `focus-ring` inset 3 px on the focused cell while the group has focus | ✅ | `keys.has-focus`; no gallery state |
| picked up | NN/G grabbed feedback | `selection` border plus caption change | ✅ | `root.picked == i` |
| picked up + focus on another cell | Spectrum keyboard drag: target highlighted as arrows move | picked border and focus ring show at the same time | ✅ | `editor.slint` |
| dragging over a cell | NN/G, Spectrum DropZone | drop highlight | ✅ | `slot.drop-over` |
| dragging outside any cell | Spectrum: drop becomes `cancel` | no highlight; release over no cell changes nothing (Rust `cell_at` returns none) | ✅ | `cell_at` in `editor_view.rs` |
| thumbnail loading / missing | — | image icon (video icon for videos) centred on the canvas colour | ✅ | gallery row (third cell) |
| disabled | | no `enabled` property; the section is only shown while a collage is selected | ➖ never disabled in use | |

## Metrics

| Property | Reference | Ours | Status |
|---|---|---|---|
| canvas width | — | 264 px (inspector column) | ✅ |
| drag space per target | NN/G: at least 1 cm × 1 cm (≈ 38 px at 96 dpi) | canvas about 264 × 148 px at 16:9; smallest cells (FourBigLeft small cells) about 88 × 49 px | ✅ |
| ring width | — | 3 px picked / drop border, 2 px focus ring | ✅ |
| badge | DESIGN §2 caption 11 px | caption-size number, 16 px high pill | ✅ |
| ghost | NN/G: visible grabbed item | 48 × 36 px | ✅ |
| drag threshold | Fluent: press-and-pan | 4 px before a press becomes a drag | ✅ |
| Delete removes the focused cell | Fluent list keyboard | Delete / Backspace → `removed(i)` | ✅ | keyboard.md |

## Behaviour and keyboard

| Rule | Reference | Ours | Status | Evidence |
|---|---|---|---|---|
| click to pick up, click another cell to swap | NN/G DM: physical, reversible | first click picks, second swaps | ✅ | `collage_cells_swap_on_two_clicks_and_on_a_drag` (`tests/ui/interaction.rs`) |
| cancel pick | Fluent: Esc cancels transient UI; Spectrum: Esc cancels drag | click the picked cell again, or Esc | ✅ | `activate()`, `keys` handler |
| drag onto another cell swaps | NN/G, Fluent, Spectrum `on` drop | release reports `dropped(i, x, y)` to `EditorState.collage-drop`; Rust hit-tests the cells and swaps | ✅ | same UI test; `collage_drop` |
| drag threshold before a drag starts | Fluent: press-and-pan | 4 px | ✅ | `cell-touch` `moved` |
| Esc during a mouse drag | Spectrum: Esc cancels | cancels: the ghost goes, the release does nothing (`drag-cancelled`) | ✅ | `collage_cells_swap_on_two_clicks_and_on_a_drag` |
| right-click on a cell | Fluent: context menu on right-click; focus follows | the cell gets the focus ring and `collage-cell-context(i)` fills the menu; `picked` and drag state do not change, so a picked cell stays picked | ✅ | `a_right_click_on_a_collage_picture_focuses_it_and_asks_for_its_menu` |
| Menu key / Shift+F10 | Fluent keyboard: Menu key opens the context menu | opens the menu of the focused cell at its centre | ✅ | same test |
| one tab stop | Fluent keyboard: tile grid = single tab stop | one `FocusScope` | ✅ | `keys` |
| arrow keys move focus | Fluent: arrows move spatially | ← ↑ previous, → ↓ next in cell order (row-major), stop at the ends; no spatial movement for non-uniform layouts | ✅ accepted deviation | Gaps |
| Home / End | Fluent GridView | first / last cell | ✅ | `keys` |
| Space / Enter picks, then swaps | Fluent: Space selects, Enter = Space; Spectrum: Enter/Space starts, Enter drops | both keys call `activate(focused)` | ✅ | `keys` |
| one undo step per swap | NN/G DM reversible; DESIGN §3 | one `SetCollage` command per swap | ✅ | `collage_cells_swap_and_layouts_change_in_place` (`editor_view.rs`) |
| immediate feedback | NN/G DM; DESIGN §3 100 ms | cells and preview update at once | ✅ | UI test |
| pick state cleared on selection change | — | `set_collage_picked(-1)` when the selected clip or layout changes | ✅ | `editor_ui/collage.rs:95` |

## Accessibility

| Rule | Reference | Ours | Status |
|---|---|---|---|
| role | Fluent GridView items | canvas role list, one list-item per cell | ✅ |
| label per cell | Spectrum DropZone: label or `aria-label` required | "Picture {n}: {file}", default action picks / swaps | ✅ |
| picked state announced | Spectrum: instructions announced | `accessible-item-selected` = picked; no separate description text | ✅ |
| keyboard-only completion | NN/G DM accessibility | full pick and swap by keyboard | ✅ |
| colour not the only cue | | border + caption + number badge | ✅ |
| focus visible | Fluent focus visual | `focus-ring` | ✅ |

## Wording

"Picture {n}: {file}" (accessible label; the plan said "Slot"), caption texts
as above, sentence case, German entries in the `.po`.

## Gaps

1. (Fixed) Esc during a mouse drag now cancels it; covered by the
   interaction test.
2. Low, arrow keys follow cell order, not spatial position. Accepted: cells
   are numbered, at most six, and order equals the badge number.
3. Low, no settle animation (NN/G ~100 ms). Accepted: the swap is a
   discrete change and the preview updates at once.
4. Low, no platform move cursor (`pointer` / `grabbing`). Accepted: the whole
   cell is also a click target, and `grabbing` signals the drag in progress.
5. Low, gallery shows only the default state; picked, hover, focus and drop
   highlight are covered by the UI test, not by a screenshot row.

Status legend: ✅ matches · ❌ gap · ➖ deliberately omitted (reason given) ·
🔒 owned by the Slint style, accepted.
