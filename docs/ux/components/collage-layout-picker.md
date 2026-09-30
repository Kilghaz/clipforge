# CollageLayoutPicker (spec card)

Status: draft 2026-09-30 (planned, not implemented)
Implementation: `crates/app/ui/components.slint` → `CollageLayoutPicker` (planned)
Gallery rows: to be added ("CollageLayoutPicker 2 / 3 / 4 pictures: default, selected, keyboard focus, hover, disabled")

## References (read, not remembered)

| Source | Page | Owns |
|---|---|---|
| Spectrum | https://react-spectrum.adobe.com/react-spectrum/ActionGroup.html | single selection with `disallowEmptySelection`; icon-only items need a tooltip (`buttonLabelBehavior="hide"`) or an `aria-label` per item; density compact/regular; `isEmphasized`; `radiogroup` role for single selection; overflow wrap / collapse; disabled group or items |
| Spectrum | https://react-spectrum.adobe.com/react-spectrum/ColorSwatchPicker.html | visual tile picker: sizes XS–L, density compact/regular/spacious, rounding "only … on a single row", localised group label, unique options (page does not document keyboard) |
| Fluent 2 / Windows | https://learn.microsoft.com/en-us/windows/apps/design/controls/radio-button | when a single-choice group is right (2–8 equal options, all visible); image content allowed; selected item takes tab focus; arrows move and "selection follows focus"; Ctrl+arrow moves focus only; no wrap at the ends; Narrator "name, RadioButton, selected, x of N" |
| Fluent 2 / Windows | https://learn.microsoft.com/en-us/windows/apps/design/input/keyboard-interactions | single tab stop for a RadioButtons-like group, Home → first, End → last; focus visual is a border around the element; no cycling in non-popup UI |
| NN/G | https://www.nngroup.com/articles/icon-usability/ | "Icon labels should be visible at all times, without any interaction from the user"; hover-only labels raise interaction cost; test icons for recognisability |

## Anatomy

| Element | Reference says | Ours (planned) | Status | Evidence |
|---|---|---|---|---|
| option tile | Spectrum ActionGroup: action buttons; ColorSwatchPicker: visual tiles in sizes XS–L; Fluent: RadioButtons content may be an image | 56 × 36 px tile; the layout drawn as small rounded cells on a dark canvas | ⏳ planned | |
| selection indicator | Spectrum: selected item emphasised (`isEmphasized`); Fluent: explicit current state ("make sure that the purpose and current state … is explicit") | 2 px accent ring | ⏳ planned | |
| visible text label per option | NN/G: labels visible at all times; Spectrum: icon-only allowed with tooltip / `aria-label` | none visible; tooltip + accessible label with the layout name ("Side by side", "Big left", "Grid" …) | ⏳ planned (conflicts with NN/G, see summary) | |
| group label | Spectrum ColorSwatchPicker: localised group `aria-label`; Fluent: `Header` on the group | `Section` title above ("Layout") + group accessible name | ⏳ planned | |
| number of options | Fluent: 2–8, more than eight → combo box | 3–4 layouts for the current picture count | ⏳ planned | |
| option set that changes with context | Fluent: "If the available options are based on an app's current context, or they can otherwise vary dynamically, use a list control" | set depends on the number of pictures in the collage | ⏳ planned (deviation: set is small and fixed per count; see summary) | |
| overflow | Spectrum: wrap (default) or collapse into a menu | 4 × 56 px + gaps fit the 264 px inspector; no overflow | ➖ never more than 4 options | |
| unique options | Spectrum ColorSwatchPicker: options must be unique | each layout geometry is distinct | ⏳ planned | |
| rounding | Spectrum ColorSwatchPicker: rounded only on a single row | one row, `radius-s` tiles | ⏳ planned | |

## States

| State | Reference says | Ours (planned) | Status | Evidence |
|---|---|---|---|---|
| default | | cells in a neutral tint on the dark canvas | ⏳ planned | |
| hover | Spectrum action button hover | hover tint | ⏳ planned | |
| pressed | Spectrum action button down | — not specified | ⏳ planned (decide: same as hover or darker) | |
| selected | Spectrum emphasised selection; Fluent always one selected after first choice | accent ring; always exactly one selected | ⏳ planned | |
| focus (keyboard) | Fluent: focus visual border around the element | ring switches to `focus-ring` on the selected tile while the group has focus (as `SwatchGroup`) | ⏳ planned | |
| disabled | Spectrum: `isDisabled` group or `disabledKeys` per item | whole group disabled (40 % opacity, no input) | ⏳ planned | |
| no selection | Fluent: allowed initially; Spectrum `disallowEmptySelection` forbids | never; a collage always has a layout | ⏳ planned | |

## Metrics

| Property | Reference | Ours (planned) | Status |
|---|---|---|---|
| tile size | Spectrum sizes XS–L (values not on the fetched page) | 56 × 36 px | ⏳ planned |
| spacing | Spectrum density compact / regular | 8 px (`space-s`) | ⏳ planned |
| selection ring | — | 2 px accent | ⏳ planned |
| click target | DESIGN §2: ≥ 24 × 24 | 56 × 36 | ⏳ planned |

## Behaviour and keyboard

| Rule | Reference | Ours (planned) | Status | Evidence (test / manual check) |
|---|---|---|---|---|
| single selection, click selects | Spectrum ActionGroup, Fluent | click selects the layout, applied at once as one undo step (DESIGN §3) | ⏳ planned | |
| one tab stop | Fluent keyboard interactions, RadioButtons | group `FocusScope`, tiles not focusable on their own | ⏳ planned | |
| Tab lands on the selected option | Fluent RadioButtons | focus ring on the selected tile | ⏳ planned | |
| arrow keys move the selection | Fluent: selection follows focus; single row: Left/Up previous, Right/Down next | ←/→ (and ↑/↓) change the layout | ⏳ planned | |
| Home / End | Fluent keyboard interactions | first / last layout | ⏳ planned | |
| no wrap at the ends | Fluent RadioButtons: "doesn't wrap focus from the first … to the last" | must stop at first / last | ⏳ planned | |
| Ctrl+arrow moves focus without selecting, Space selects | Fluent RadioButtons | — every arrow applies a layout at once; cheap and undoable | ➖ one undo step per change, preview is the canvas | |

## Accessibility

| Rule | Reference | Ours (planned) | Status |
|---|---|---|---|
| group role and name | Spectrum: `radiogroup`; Fluent `Header` | groupbox / radio group + "Layout" | ⏳ planned |
| option name and checked state | Fluent Narrator "name, RadioButton, selected, x of N"; Spectrum `aria-label` per item | accessible label = layout name, checkable, checked | ⏳ planned |
| position "x of N" | Fluent Narrator | — Slint exposes no set position | ➖ Slint limitation |
| contrast (UI 3:1) | | cells vs canvas and ring vs pane to check after implementation | ⏳ planned |
| focus visible | Fluent focus visual | `focus-ring` colour | ⏳ planned |

## Wording

Layout names in sentence case, no punctuation, each with a German entry:
"Side by side", "Stacked", "Big left", "Big top", "Grid" (final list from the
layout catalogue). Group label "Layout".

## Gaps

To be filled after implementation.

Status legend: ✅ matches · ❌ gap · ➖ deliberately omitted (reason given) ·
🔒 owned by the Slint style, accepted · ⏳ planned, not built yet.
