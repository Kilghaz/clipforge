# ZoomControl (spec card)

Status: draft 2026-12-17
Implementation: `crates/app/ui/components.slint` → `ZoomControl`
Gallery rows: "ZoomControl: Fit (100 %, Fit disabled), 25 %" in `crates/app/ui/gallery.slint`
Used in: right end of the editor's top toolbar (#33); view logic in `crates/app/src/editor_view/monitor.rs`.

Why custom: a composition of std `Slider`, `Icon`, `SecondaryText` and `ActionButton`; no single std widget offers slider, readout and a reset. Same shape as the timeline zoom, plus the readout and "Fit".

## References (not fetched while writing this draft; to be read in the ux-review)

| Source | Page | Owns |
|---|---|---|
| Fluent 2 / Windows | https://learn.microsoft.com/en-us/windows/apps/design/controls/slider | slider with end icons, value shown next to it |
| Adobe Spectrum | https://spectrum.adobe.com/page/slider/ | editor zoom slider, value label |
| NN/G | https://www.nngroup.com/articles/visibility-system-status/ | the readout shows the current zoom; "Fit" is the way back |

## Anatomy

| Element | Ours | Status | Evidence |
|---|---|---|---|
| zoom-out / zoom-in icons | `Icons.zoom-out` / `zoom-in`, `icon-s`, decorative | ✅ | gallery |
| slider | std `Slider`, 96 px, 0.1 to 1.0, label and tooltip "Monitor zoom" | ✅ | gallery, `tests/ui/monitor.rs` |
| readout | 40 px, right-aligned, "25 %" (rounded percent of Fit) | ✅ | gallery |
| Fit | `ActionButton` "Fit", disabled at 100 % | ✅ | `tests/ui/monitor.rs` |

## Behaviour

| Rule | Ours | Status | Evidence |
|---|---|---|---|
| slider | sets `EditorState.monitor-zoom` | ✅ | test |
| Fit | sets 1.0 | ✅ | test |
| Alt/Option + wheel over the monitor | same value, `1.0025^delta`, clamped | ✅ | tests, keyboard.md |
| automatic changes | none; not saved; starts at Fit | ✅ | test, manual-checks.md |

## Gaps

None known; keyboard shortcut and zoom above Fit are out of scope (#33).
