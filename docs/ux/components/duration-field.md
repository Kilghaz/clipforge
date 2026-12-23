# DurationField (spec card)

Status: audited 2026-12-23
Implementation: `crates/app/ui/editor.slint` → `DurationField` (std `LineEdit` + two `IconButton`s), `crates/app/src/editor_ui/durations.rs`
Gallery rows: "DurationField (inspector form), 248 px wide: default, hundredths, at the shortest, disabled" in `crates/app/ui/gallery.slint`
Used in: photo duration (0.1–600 s, step 0.5), transition (0.1–10 s, 0.1), text duration (0.2–3600 s, 0.5), animation in / out (0.1–10 s, 0.1), music fade in / out (0–60 s, 0.5)

Why: users found the sliders hard to use and want exact values. Percentages (volume) and zoom stay sliders.

## References (read, not remembered)

| Source | Page | Owns |
|---|---|---|
| Fluent 2 / Windows | https://learn.microsoft.com/en-us/windows/apps/design/controls/number-box | inline step buttons; Up / Down small step, Page Up / Down large step; invalid input is overwritten with the last valid value on Enter or blur; buttons disabled at the limits |
| Spectrum | https://react-spectrum.adobe.com/react-spectrum/NumberField.html | commit on blur, step button and arrow key; value clamped to the limits; label required |

## Anatomy

| Element | Reference says | Ours | Status | Evidence |
|---|---|---|---|---|
| label | above the field | accordion title or `SecondaryText` above; `label` feeds the accessible name | ✅ | scene `editor` |
| number | formatted value | up to two decimals ("4", "3.25"), std `LineEdit` | ✅ | gallery |
| unit | Spectrum: part of the format | "s" after the field, so it is never in the way of typing | ✅ | gallery |
| step buttons | Fluent: inline beside the control | two quiet `IconButton`s, chevron up / down, "Longer" / "Shorter" | ✅ | gallery |

## States

| State | Reference says | Ours | Status | Evidence |
|---|---|---|---|---|
| default / hover / focus | | std `LineEdit` and `IconButton` | 🔒 | |
| at a limit | that step button disabled | same | ✅ | gallery |
| disabled | | field, unit and buttons (Cut, no animation) | ✅ | gallery |
| invalid | last valid value on Enter or blur | same | ✅ | `the_photo_duration_field_takes_exact_values` |

## Metrics

| Property | Reference | Ours | Status |
|---|---|---|---|
| height | 32 px controls | `Theme.control-height` | ✅ |
| spacing | 4 px within a group | `Theme.space-xs` | ✅ |

## Behaviour and keyboard

| Rule | Reference | Ours | Status | Evidence |
|---|---|---|---|---|
| Enter, a step or leaving the field applies; one undo step each | Spectrum | `duration-commit`, `duration-finish` | ✅ | `the_photo_duration_field_takes_exact_values` |
| clicking another clip applies the time to the clip it was typed for | — (ours) | `PendingDuration` is applied before any other editor action, dropped if the selection changed otherwise | ✅ | `a_typed_duration_goes_to_the_clip_it_was_typed_for` |
| exact values | the reason for the field | hundredths of a second; not rounded to the step | ✅ | `typed_seconds_are_exact_hundredths` |
| accepts "3.25", "3,25", "1:02.5" | — (ours) | `format::parse_time` | ✅ | `time_fields_round_trip_and_accept_both_decimal_marks` |
| ↑ / ↓ one step, Page Up / Down ten | Fluent | same | ✅ | same test (↑) |
| Escape puts the old value back | DESIGN §3 | while something is typed | ✅ | same test |
| Ctrl/Cmd+Z and Ctrl+Y act on the project unless something is typed | DESIGN §3 undo | same | ✅ | same test |
| mouse wheel changes the value | Fluent, Spectrum | no: the inspector scrolls, a value must not change on the way | ➖ | |

## Accessibility

| Rule | Reference | Ours | Status |
|---|---|---|---|
| label | required | "Photo duration, seconds" | ✅ |
| step buttons | labelled | "Longer" / "Shorter"; no tab stops, the arrow keys do the same | ✅ |

## Wording

"Longer" / "Shorter" ("Länger" / "Kürzer") rather than "Increase": it says what happens to the clip.

## Gaps

1. **nice** — The decimal mark shown is a point in German too (as everywhere in the inspector, AUDIT-2026-09 #11); a comma can be typed.
