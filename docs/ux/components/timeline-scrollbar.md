# TimelineScrollBar (spec card)

Status: draft 2026-12-01
Implementation: `crates/app/ui/components.slint` → `TimelineScrollBar`
Gallery rows: "TimelineScrollBar 480 px: start, middle, end, content shorter than view, disabled" in `crates/app/ui/gallery.slint`
Used in: placed under the timeline strip by ST-20 (#25).

Why custom: Slint's std-widgets export no standalone `ScrollBar`, and replacing the strip's `Flickable` by a `ScrollView` would break its gestures (see `std-widgets.md`). The component never writes the Flickable; the owner applies `scrolled(content-x)`.

## References (not fetched while writing this draft; to be read in the ux-review)

| Source | Page | Owns |
|---|---|---|
| Fluent 2 / Windows | https://learn.microsoft.com/en-us/windows/apps/design/controls/scroll-controls | thumb and track, paging by one view on a track click, always-visible option |
| Apple HIG | https://developer.apple.com/design/human-interface-guidelines/scroll-views | macOS "always show scroll bars" setting; we always show it (ticket #25 decision) |

## Anatomy

| Element | Reference says | Ours | Status | Evidence |
|---|---|---|---|---|
| track | full length, subtle surface | `Theme.scrollbar-height` (12 px) tall, `Theme.surface-pane` | ✅ | gallery |
| thumb | length = view / content | `max(24 px, view / content × track)`, 2 px inset, fully rounded, `Theme.surface-card` | ✅ | gallery |
| arrow buttons | Fluent: optional | — the timeline has Home / End and transport buttons (ST-21) | ➖ | |

## States

| State | Ours | Status | Evidence |
|---|---|---|---|
| default | thumb `surface-card` | ✅ | gallery |
| hover | thumb `control-hover` (as `IconButton`) | ✅ | manual-checks.md |
| pressed (dragging) | thumb `control-pressed` | ✅ | manual-checks.md |
| focus | not focusable: the timeline owns the keys (Home / End, arrows) | ➖ | |
| disabled | thumb `control-disabled`, no interaction | ✅ | gallery |
| content shorter than view | thumb fills the track, nothing moves | ✅ | gallery |

## Metrics

| Property | Ours | Status |
|---|---|---|
| height | 12 px (`Theme.scrollbar-height`) | ✅ |
| thumb height / radius | height − 4 px / half its height | ✅ |
| min thumb width | 24 px | ✅ |

## Behaviour and keyboard

| Rule | Ours | Status | Evidence |
|---|---|---|---|
| drag thumb | content-x follows proportionally, clamped to [view − content, 0] | ✅ | ST-20 `tests/ui/timeline_nav.rs` |
| click on track | pages by one view width towards the click | ✅ | ST-20 test |
| keyboard | none here | ➖ | timeline keys |

## Accessibility

| Rule | Ours | Status |
|---|---|---|
| role / label | `slider`, "Timeline position" | ✅ |
| value | 0..100, percent of the scrollable range scrolled | ✅ |
| contrast (UI 3:1) | thumb vs track: to be checked in the visual pass | ❌ |

## Wording

"Timeline position" (German "Position in der Zeitleiste"), accessibility label only.

## Gaps

1. Thumb/track contrast not measured (should): check in the ux-review on the gallery PNG.
2. References not read in this draft (should).
