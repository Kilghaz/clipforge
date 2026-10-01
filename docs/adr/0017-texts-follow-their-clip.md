# ADR-0017: Texts follow the clip under them

Date: 2026-10-01
Status: Accepted

## Context

Texts live on their own lanes with absolute start times (Milestone 5).
Reordering, trimming, removing or inserting clips moves the pictures but
leaves every text where it was, so after a few edits titles sit over the
wrong photos (UX audit 2026-09, W1). The user asked that a text stay with
the timeline item it sits on for most of its span, copying every movement
of that item, while texts can still be moved on their own.

## Decision

- `TextItem` gets an optional `TextAnchor { clip, offset }`: the clip that
  covers most of the text's span and the text's start relative to the
  clip's origin (its start for stills, `start − in_point` for videos, so a
  trim of the in point keeps the text over the same frame).
- `Command::apply` runs the step, then `Project::follow_text_anchors`:
  every anchored text whose clip still exists moves to `origin + offset`.
  A text that would overlap another on its lane moves to a free lane. The
  inverse records the texts before following, so one undo restores the
  exact state.
- `InsertTexts` and `SetTexts` anchor every text whose anchor is `None`.
  The app clears the anchor when the user changes a text's start or
  duration (dragging, typing, Alt+arrows), so a moved text anchors anew to
  the clip under its new place. Editing anything else keeps the anchor.
- A text whose clip is removed keeps its time and its (dangling) anchor
  until it is next moved; it does not move with anything.
- The anchor is always serialised. Projects from before this ADR anchor
  their texts on load (texts without the `anchor` key).

## Consequences

- Clip edits stay one undo step even when they move many texts.
- There is no "free text" toggle: a text is always attached to the clip it
  sits on. Moving it on its own is moving it to another place, which
  re-anchors it.
- The property test checks that anchored texts sit at their anchor after
  any random sequence of commands.
