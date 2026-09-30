# Inspector accordion — behaviour decisions

The user wants a tidier inspector: sections that fold away, several open at
once (user request 2026-09-30).

References: Spectrum Accordion (`allowsMultipleExpanded`), Fluent Expander
(summaries in the header, never auto-collapse). Card:
`components/accordion-section.md`.

- Every section of the clip, text and music inspector is an
  `AccordionSection`; the context line on top and the "Remove text" button
  stay outside.
- Open or closed is per section, kept for the session in `InspectorSections`
  so selecting another clip keeps the layout. Start closed: Framing, Motion,
  text Timing / Animation in / Animation out, music Fades / Length (used
  least); everything else starts open.
- Closed sections summarise their value on the right of the header.
- Sections sit flush with a divider above each header instead of 24 px gaps.
- Keyboard: header is a tab stop; Enter / Space toggle; T opens the
  transition section before focusing its picker.
- Undo: none, this is view state.
- Motion (user request 2026-09-30, "a bit more elegant, not long"):
  sections slide and fade over 220 ms, chevrons cross-fade over 120 ms; the
  library panel slides in and out, the details strip slides, the inspector
  fades between clips, texts and music. Nothing animates with the system's
  reduce-motion setting.
