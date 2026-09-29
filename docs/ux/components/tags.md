# Tags: TagChipView, TagDots and the tags flyout (spec card)

Status: draft 2026-09-29
Implementation: `crates/app/ui/library.slint` → `TagChipView`, `TagDots`,
`TagPanel` (in `tags-popup`), the `Tags ▸` submenu of `cell-menu`;
controller `library_ui::{create_tag, toggle_tag_on_selection}`, filter
`ViewState::tags`
Gallery rows: "Library organisation…" (chips, dots); scene
`library-folders` (active filter chips)

## References (read, not remembered)

| Source | Page | Owns |
|---|---|---|
| Spectrum | https://spectrum.adobe.com/page/tag/ | tag anatomy, removable tags, tag group |
| Fluent 2 / Windows | https://learn.microsoft.com/en-us/windows/apps/design/controls/menus-and-context-menus | checkable menu items, submenus |
| NN/G | https://www.nngroup.com/articles/applying-filters/ | show active filters, one-click remove, clear all |

## Anatomy

| Element | Reference says | Ours | Status | Evidence |
|---|---|---|---|---|
| colour | (user request) | 8 fixed colours, `Theme.tag-colors` | ✅ | gallery |
| label | Spectrum: text | caption | ✅ | gallery |
| remove | Spectrum: clear button on removable tags | × 12 px, accessible "Remove tag …" | ✅ | gallery |
| dots on cells | compact indicator | up to three 8 px dots, bottom left of the thumbnail | ✅ | gallery |
| flyout | filter checkboxes, edit, delete, new | `TagPanel` in a `PopupWindow`, `SwatchGroup` for the colour | ✅ | manual-checks |

## Behaviour

| Behaviour | Reference | Ours | Status | Evidence |
|---|---|---|---|---|
| filter | NN/G: active filters visible and removable | chips under the filter bar, "Clear tags"; items need all checked tags | ✅ | `tags_are_unique_by_label_and_filter_by_all_of_them` |
| assign | Fluent checkable items | context menu Tags ▸, checked when every selected item has it; toggles for the selection | ✅ | `tag_state` tests |
| create while assigning | | "New tag…" opens the flyout in assign mode | ✅ | manual-checks |
| duplicate label | | same label (any case) is the same tag | ✅ | catalogue test |
