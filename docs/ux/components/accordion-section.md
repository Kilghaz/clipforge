# AccordionSection (spec card)

Status: reviewed 2026-09-30
Implementation: `crates/app/ui/components.slint` → `AccordionSection`; used by every section of the inspector (`crates/app/ui/editor.slint`, `Inspector`); open state in the `InspectorSections` global
Gallery rows: "AccordionSection (inspector, 280 px): expanded; collapsed with its summary; collapsed with keyboard focus"

## References (read, not remembered)

| Source | Page | Owns |
|---|---|---|
| Spectrum | https://react-spectrum.adobe.com/react-spectrum/Accordion.html | a group of disclosures (title + panel); single expansion by default, `allowsMultipleExpanded` for several; panel role `group`; heading level for titles; disabled; quiet style |
| Fluent 2 / Windows | https://learn.microsoft.com/en-us/windows/apps/design/controls/expander | header always visible, content pushes other UI (no overlay, no light-dismiss); expands downwards by default; summarise the content's selections in the header while collapsed; auto-collapsing others "takes control away from the user"; do not give the expander a fixed height |

## Anatomy

| Element | Reference says | Ours | Status | Evidence |
|---|---|---|---|---|
| header | Spectrum DisclosureTitle, Fluent Header | full-width 40 px row, hover tint, divider above | ✅ | gallery row |
| chevron | expand direction cue | right when closed, down when open, 16 px | ✅ | gallery row |
| title | heading | `SectionLabel` (12 semibold) in the text colour | ✅ | |
| summary while collapsed | Fluent: selected options summarised in the header | caption on the right, elided (duration, transition + time, motion, fit, colours, song count, fades …) | ✅ | scenes `populated`, `text`, `music` |
| content | Spectrum panel, Fluent content pushes | the section's controls, 8 px apart, 16 px below | ✅ | |

## States

| State | Reference says | Ours | Status | Evidence |
|---|---|---|---|---|
| expanded / collapsed | | `expanded`, bound to `InspectorSections.*` | ✅ | gallery row |
| hover | | hover tint on the header | ✅ | |
| focus (keyboard) | focus visual | 2 px focus ring around the header | ✅ | gallery row 3 |
| disabled | Spectrum `isDisabled` | none: inspector sections are shown only when they apply | ➖ not needed | |
| animation | DESIGN §2 panel motion | content height and opacity ease over `motion-panel` (220 ms); the chevrons cross-fade over `motion-fast`; none with reduce motion | ✅ | `inspector_sections_open_and_close_and_keep_their_state` (mid-way and settled) |

## Behaviour and keyboard

| Rule | Reference | Ours | Status | Evidence |
|---|---|---|---|---|
| several open at once | Spectrum `allowsMultipleExpanded`; Fluent: auto-collapse takes control away | each section on its own | ✅ | |
| click or Enter / Space toggles | Fluent header interaction | `TouchArea` + `FocusScope` | ✅ | `inspector_sections_open_and_close_and_keep_their_state` |
| hidden content not reachable | | `visible: false`, height 0: out of the tab order | ✅ | same test |
| Framing holds the transform group | | Framing: Fit, Rotate, Focus point, then (#27) the Transform toggle, eight value fields, Reset and a caption; see `decisions/free-transform.md` | ✅ | |
| state survives rebuilds | | `InspectorSections` global (per session); rarely used sections (framing, motion, text timing and animations, music fades and length) start closed | ✅ | |
| a shortcut into a closed section opens it | | T opens "Transition into clip" first | ✅ | `focus-transition` |
| no fixed height | Fluent | content height = its preferred height | ✅ | |

## Accessibility

| Rule | Reference | Ours | Status |
|---|---|---|---|
| header role and state | Spectrum disclosure button, expanded | button, expandable, expanded; the summary as description | ✅ |
| panel role group | Spectrum | not exposed by Slint layouts | ➖ Slint limitation |
| contrast | UI 3:1 | text colour on the pane; chevron secondary text | ✅ |

## Gaps

1. Low, the open state is kept for the session only; the app saves no UI
   layout state (library width, list mode) across restarts either.
2. Low, the chevron cross-fades instead of turning: a rotation would not
   show in the offscreen renderer the screenshot checks use.
