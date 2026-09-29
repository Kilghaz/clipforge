# ProjectsWindow and ProjectCardView (spec card)

Status: draft 2026-09-29
Implementation: `crates/app/ui/projects_window.slint` → `ProjectsWindow`,
`ProjectCardView`; controller `crates/app/src/projects_ui.rs`, folder and
summaries `crates/app/src/projects.rs`
Gallery rows: "Project cards…"; scene `projects`

## References (read, not remembered)

| Source | Page | Owns |
|---|---|---|
| Fluent 2 / Windows | https://learn.microsoft.com/en-us/windows/apps/design/controls/listview-and-gridview | card grid, selection, Enter opens |
| Fluent 2 / Windows | https://learn.microsoft.com/en-us/windows/apps/design/controls/dialogs-and-flyouts/dialogs | confirmation for destructive actions, button order |
| Primer | https://primer.style/product/ui-patterns/saving | automatic saving without a save step |
| NN/G | https://www.nngroup.com/articles/confirmation-dialog/ | confirm only destructive, irreversible actions; name the object |

## Anatomy

| Element | Reference says | Ours | Status | Evidence |
|---|---|---|---|---|
| cover | recognition over recall | first photo / video, 16:9, `image-fit: cover`; filmstrip icon when empty | ✅ | scene `projects` |
| title | | semibold, elided; "Untitled slideshow" in secondary colour | ✅ | gallery |
| facts | | event date (or "No event date"), "12 clips · 2:30", "Edited …" | ✅ | gallery |
| current project | | "Current" badge on the cover | ✅ | gallery |
| header | | title, "Open a file…", primary "New project", search, sort | ✅ | scene `projects` |
| empty states | Primer empty states | "No projects yet" with New project; "No project matches" with Clear search | ✅ | code |

## Behaviour and keyboard

| Behaviour | Reference | Ours | Status | Evidence |
|---|---|---|---|---|
| open | double-click, Enter, default action | opens in the editor and closes the browser | ✅ | `a_project_card_opens_and_esc_closes_the_browser` |
| rename | F2 / context menu, inline | `LineEdit` on the card; the open project renames through the editor (undoable) | ✅ | manual-checks |
| delete | NN/G: confirm, name it | overlay "Delete "…"?", Enter / Delete, Esc cancels | ✅ | manual-checks |
| duplicate, show in folder | context menu | "… (copy)" | ✅ | `import_duplicate_and_delete` |
| arrows | Fluent grid | move the selection by one / by a row | ✅ | manual |
| Esc, Cmd/Ctrl+W | window convention | close the browser | ✅ | test |
