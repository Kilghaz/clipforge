# SharpnessBadge (spec card)

Status: new 2026-12 (#30, ST-22)
Implementation: `crates/app/ui/components.slint` -> `SharpnessBadge` (inherits `Badge`); used by `CellView` and `ListItemView` in `crates/app/ui/library.slint`; level and score from `sharpness_cell` in `crates/app/src/library_view.rs`
Gallery rows: "Badges: ..." (three levels), "Library cells: ..." and "Library list rows (720 px)" in `crates/app/ui/gallery.slint`

## References (read, not remembered)

| Source | Page | Owns |
|---|---|---|
| Spectrum | https://react-spectrum.adobe.com/react-spectrum/Badge.html | icon badge, `aria-label` when icon-only |
| Spectrum | https://react-spectrum.adobe.com/react-spectrum/StatusLight.html | positive / notice / negative semantic colours |
| NN/G | https://www.nngroup.com/articles/icon-usability/ | icons need labels; colour must not be the only cue |

## Anatomy and states

| Element | Ours | Status |
|---|---|---|
| Level 0 sharp | `Icons.checkmark-starburst`, `Theme.success` | ok |
| Level 1 slightly blurry | `Icons.blur`, `Theme.warning` | ok |
| Level 2 too blurry | `Icons.eye-off`, `Theme.danger` | ok |
| Level -1 | not drawn | ok |
| Colour-blind safe | three different icon shapes, not colour alone; none reuses an existing meaning (checkmark-circle = in project, warning = missing file, error-circle = failed file) | ok |
| Name | tooltip and accessible label "Too blurry – sharpness 18" (word and score) | ok |
| Metrics | 22 px `Badge` box, 4 px inset bottom-right of the thumbnail | ok |
| Interaction | none (non-interactive); the "Blurry only" toggle and the Sharpness sort act on the library | n/a |

Thresholds come from `clipforge_media::sharpness::Level`, never duplicated in the UI.
