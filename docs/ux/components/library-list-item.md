# ListItemView and ColumnHeader (spec card)

Status: draft 2026-09-29
Implementation: `crates/app/ui/library.slint` → `ListItemView`,
`ColumnHeader`; `library_view::{list_columns, header_sort, rows_in_band,
LIST_ROW_HEIGHT}`
Gallery rows: "Library list rows (560 px)…"; scene `library-list`

## References (read, not remembered)

| Source | Page | Owns |
|---|---|---|
| Fluent 2 / Windows | https://learn.microsoft.com/en-us/windows/apps/design/controls/listview-and-gridview | selection, keyboard, details view |
| Spectrum | https://spectrum.adobe.com/page/table/ | column headers sort on click, sort indicator, dense rows |
| NN/G | https://www.nngroup.com/articles/data-tables/ | right-align numbers, keep the identifying column first |

## Anatomy

| Element | Reference says | Ours | Status | Evidence |
|---|---|---|---|---|
| thumbnail | (user request: large enough to see) | 48 px, contain | ✅ | gallery |
| name column | first, flexible | stretches; "in project" / status icon before it; folder path under it while searching | ✅ | scene `library-folders` |
| date, type, length, tags, size | Spectrum table cells | fixed widths; numbers right-aligned | ✅ | gallery |
| column headers | Spectrum: sortable header, chevron on the active one | `ColumnHeader`, click sorts, again reverses | ✅ | `tag_states_list_columns_and_header_sorting` |
| narrow panel | drop least important columns | Size, Tags, Length, Type, Date drop in that order | ✅ | `list_columns` |
| Sharpness column (#30) | Spectrum table cells | 72 px after Size: `SharpnessBadge` plus the score, empty for videos, audio and unchecked photos; header sorts blurriest first; dropped before Size (below 700 px) | ✅ | gallery "Library list rows", `list_columns` |

## States

| State | Reference says | Ours | Status | Evidence |
|---|---|---|---|---|
| hover | | `hover-tint` | ✅ | manual |
| selected | DESIGN §3 | `selection-tint` + 2 px selection border | ✅ | gallery |
| focus (keyboard) | Fluent focus visual | 2 px `focus-ring` inset | ✅ | manual |
| pending / failed / cloud / missing | | icon before the name | ✅ | scene `library-list` |

## Behaviour and keyboard

Same as the grid (`library-cell.md`): click, Shift / Cmd-Ctrl selection,
marquee (rows), ↑ ↓ Home End Page keys, Space, Enter adds to the
timeline, drag to the timeline or onto a folder, right-click menu.
