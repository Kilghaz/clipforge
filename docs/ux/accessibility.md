# Accessibility (M8 pass)

What is checked automatically, what was checked by hand, and the known gaps.

## Automated (`crates/app/tests/accessibility.rs`, runs in CI)

- Every visible button, checkbox, switch, combo box, slider, spin box, text
  input, list item and tab has an accessible name (label, or placeholder for
  text inputs) in the component gallery (every component in every state),
  the main window (empty, clip, text and music inspector) and the export
  window (Advanced open).
- InfoBars are polite live regions. The editor status line, the library
  status bar and the export progress text are polite live regions too.
- Keyboard: `crates/app/tests/ui_interaction.rs` drives the export window,
  the app-wide shortcuts, the font picker and the timeline by keyboard and
  pointer; `docs/ux/keyboard.md` is checked against the key handlers.

## By hand (see `manual-checks.md`)

- VoiceOver (macOS) and Narrator (Windows) read the toolbar, library cells,
  timeline clips and inspector controls with their names.
- Every control shows a focus ring when reached with Tab.
- The app is usable at 200 % display scaling and at 900 × 560.

## Known gaps

| Gap | Why | Mitigation |
|---|---|---|
| Tab can leave the Settings dialog into the page beneath | Slint 1.18 has no focus trap / inert | Esc closes it; it is small and non-destructive; Export is its own window now |
| Focus does not return to the opener after a dialog closes | no API for it | the keyboard focus lands on the editor, where the shortcuts work |
| No high-contrast theme | dark only by design (ADR-0009) | colours come from the platform palette; contrast checked in the visual pass |
| Live regions depend on the platform bridge (AccessKit) | Slint's accessibility layer | verified by hand with VoiceOver / Narrator |
