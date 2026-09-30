# CollageLayoutPicker (spec card)

Status: reviewed 2026-09-30
Implementation: `crates/app/ui/components.slint` → `CollageLayoutPicker`; used in the editor inspector `Section` "Collage" (`crates/app/ui/editor.slint`, `if EditorState.has-collage-target`)
Gallery rows: "CollageLayoutPicker: three layouts with the name below; selected, keyboard-free / disabled; portrait project" (`crates/app/ui/gallery.slint`)

## References (read, not remembered)

| Source | Page | Owns |
|---|---|---|
| Spectrum | https://react-spectrum.adobe.com/react-spectrum/ActionGroup.html | single selection with `disallowEmptySelection`; icon-only items need a tooltip (`buttonLabelBehavior="hide"`) or an `aria-label` per item; density compact/regular; `isEmphasized`; `radiogroup` role for single selection; overflow wrap / collapse; disabled group or items |
| Spectrum | https://react-spectrum.adobe.com/react-spectrum/ColorSwatchPicker.html | visual tile picker: sizes XS–L, density compact/regular/spacious, rounding "only … on a single row", localised group label, unique options (page does not document keyboard) |
| Fluent 2 / Windows | https://learn.microsoft.com/en-us/windows/apps/design/controls/radio-button | when a single-choice group is right (2–8 equal options, all visible); image content allowed; selected item takes tab focus; arrows move and "selection follows focus"; Ctrl+arrow moves focus only; no wrap at the ends; Narrator "name, RadioButton, selected, x of N" |
| Fluent 2 / Windows | https://learn.microsoft.com/en-us/windows/apps/design/input/keyboard-interactions | single tab stop for a RadioButtons-like group, Home → first, End → last; focus visual is a border around the element; no cycling in non-popup UI |
| NN/G | https://www.nngroup.com/articles/icon-usability/ | "Icon labels should be visible at all times, without any interaction from the user"; hover-only labels raise interaction cost; test icons for recognisability |

## Anatomy

| Element | Reference says | Ours | Status | Evidence |
|---|---|---|---|---|
| option tile | Spectrum ActionGroup: action buttons; ColorSwatchPicker: visual tiles in sizes XS–L; Fluent: RadioButtons content may be an image | 28 px tall, width = 28 px × project aspect (min 24 px, about 50 px at 16:9); layout drawn as inset cells on a `surface-card` tile, `radius-s` | ✅ | gallery row (landscape + portrait) |
| selection indicator | Spectrum: selected item emphasised; Fluent: explicit current state | 2 px `selection` ring with 2 px gap (4 px padding around the tile); selected cells also drawn in `selection` | ✅ | gallery row |
| visible text label per option | NN/G: labels visible at all times; Spectrum: icon-only allowed with tooltip / `aria-label` | name of the selected layout as `Caption` below the tiles, tooltip and accessible label on every tile (resolves the planned NN/G conflict for the current choice; the other names stay hover-only) | ✅ | gallery row; `components.slint` `Caption`, `Tooltip` |
| group label | Spectrum ColorSwatchPicker: localised group `aria-label`; Fluent: `Header` | `SecondaryText` "Layout" above in the inspector `Section`; `label` = group accessible name ("Collage layout"), role groupbox | ✅ | `editor.slint` |
| number of options | Fluent: 2–8, more than eight → combo box | 3 to 4 layouts per picture count (`CollageLayout::for_count`) | ✅ | `core/src/collage.rs` |
| option set that changes with context | Fluent: use a list control when options vary dynamically | set follows the picture count; small and fixed per count, so tiles stay | ✅ accepted deviation | Gaps |
| overflow | Spectrum: wrap or collapse into a menu | none needed: projects are 16:9 or 9:16 (`Aspect`), and 4 tiles at 16:9 take 256 px of the 264 px column | ➖ no wider frame exists | scene `collage`, `narrow-collage` |
| unique options | Spectrum ColorSwatchPicker: options must be unique | each layout geometry is distinct | ✅ | `CollageLayout::ALL` |
| rounding | Spectrum ColorSwatchPicker: rounded only on a single row | one row, `radius-s` tiles | ✅ | gallery row |

## States

| State | Reference says | Ours | Status | Evidence |
|---|---|---|---|---|
| default | | cells in `text-secondary` on `surface-card` | ✅ | gallery row |
| hover | Spectrum action button hover | tile brightens, `hover-tint` ring | ✅ | `components.slint` `tile-touch.has-hover` |
| pressed | Spectrum action button down | no distinct state; the click applies the layout at once | ❌ | Gaps |
| selected | Spectrum emphasised selection; Fluent always one selected | `selection` ring and cells; always exactly one | ✅ | gallery row |
| focus (keyboard) | Fluent: focus visual border around the element | ring switches to `focus-ring` on the selected tile while the group has focus | ✅ | `group-focus.has-focus`; not shown in the gallery (no focus row) |
| disabled | Spectrum: `isDisabled` group | whole group at 40 % opacity, no input | ✅ | gallery row (second picker) |
| no selection | Spectrum `disallowEmptySelection` | never; a collage always has a layout | ✅ | `selected-index` always set |

## Metrics

| Property | Reference | Ours | Status |
|---|---|---|---|
| tile size | Spectrum sizes XS–L (values not on the fetched page) | 28 px × (28 px × aspect), min width 24 px | ✅ |
| spacing | Spectrum density compact / regular | `space-s` (8 px) between tile pads, `space-xs` to the caption | ✅ |
| selection ring | — | 2 px, 2 px gap | ✅ |
| click target | DESIGN §2: ≥ 24 × 24 | tile ≥ 24 × 28 (ring pad adds 8 px each way) | ✅ |

## Behaviour and keyboard

| Rule | Reference | Ours | Status | Evidence |
|---|---|---|---|---|
| single selection, click selects | Spectrum ActionGroup, Fluent | click selects and focuses the group; applied at once as one undo step (DESIGN §3) | ✅ | `select(i)` → `changed` |
| one tab stop | Fluent keyboard interactions | one `FocusScope` for the group, tiles not focusable | ✅ | `group-focus` |
| Tab lands on the selected option | Fluent RadioButtons | ring shows on the selected tile | ✅ | `focus-ring` on selected |
| arrow keys move the selection | Fluent: selection follows focus | ← ↑ previous, → ↓ next | ✅ | `key-pressed`; `keyboard.md` |
| Home / End | Fluent keyboard interactions | first / last layout | ✅ | `key-pressed` |
| no wrap at the ends | Fluent RadioButtons | `max(0, …)` / `min(len-1, …)` stop at the ends | ✅ | `key-pressed` |
| Ctrl+arrow moves focus without selecting, Space selects | Fluent RadioButtons | every arrow applies a layout at once; cheap and undoable | ➖ one undo step per change, the canvas is the preview | |

## Accessibility

| Rule | Reference | Ours | Status |
|---|---|---|---|
| group role and name | Spectrum: `radiogroup`; Fluent `Header` | role groupbox, name "Collage layout" | ✅ |
| option name and checked state | Fluent Narrator; Spectrum `aria-label` per item | tile role button, checkable, checked, label = layout name, default action selects | ✅ |
| position "x of N" | Fluent Narrator | Slint exposes no set position | ➖ Slint limitation |
| contrast (UI 3:1) | | cells vs tile and ring vs pane not measured | ❌ |
| focus visible | Fluent focus visual | `focus-ring` colour on the ring | ✅ |

## Wording

Layout names in sentence case, no punctuation, each with a German entry
("Side by side", "Stacked", "Large left", "Three columns", "Large top",
"Grid" …; the list follows `CollageLayout::ALL`). Group label "Layout".

## Gaps

1. (Resolved) Overflow: tile width follows the project aspect, and four
   tiles at 16:9 take 256 px of the 264 px column. Projects are only 16:9 or
   9:16, so nothing wider exists; a new aspect would need a width cap.
2. Low, contrast not measured: cells vs tile and ring vs pane were judged by
   eye in the screenshots only.
3. Low, no distinct pressed state: hover tint remains while pressed. Accepted:
   the click applies the layout at once, so the pressed moment is not visible.
4. Low, other layout names are hover-only: only the selected name is visible
   (NN/G icon labels). Accepted: the tiles are drawings of the layout, four at
   most, and the choice is previewed on the canvas and undoable.
5. Low, dynamic option set: Fluent suggests a list control. Accepted: at most
   four fixed options per picture count.
6. Low, no gallery row shows keyboard focus (the label of the row says
   "keyboard-free").

Status legend: ✅ matches · ❌ gap · ➖ deliberately omitted (reason given) ·
🔒 owned by the Slint style, accepted.
