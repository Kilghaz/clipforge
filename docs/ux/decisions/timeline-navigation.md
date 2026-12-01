# Timeline navigation (#25) — behaviour decisions

The user wants to reach the start, the end or any point of a long timeline
quickly and keep their place while zooming.

References: Fluent 2 scroll controls (thumb, track paging), Apple HIG scroll
views (always show scroll bars), NN/G on visibility of system status and
user control. Card: `components/timeline-scrollbar.md`.

- **Always-visible scrollbar** under the lanes, full strip width, also when
  nothing can scroll (then the thumb fills the track). It tells the user how
  long the show is and where they are, so it is never hidden.
- **Drag the thumb** moves the view proportionally; releasing a drag never
  pages. **Click on the track** pages by one view width towards the click
  (Fluent).
- **Zoom keeps the playhead in place** on screen: slider, View menu and
  Cmd/Ctrl +/-. If the playhead is off screen, the view centres on it. The
  strip keeps its own copy of the zoom the view belongs to (`view-pps`),
  because the slider's two-way binding has already changed the zoom when its
  `changed` fires.
- **Zoom to fit** shows the whole show (view starts at 0).
- **Wheel step**: one notch of a mouse wheel moves the view by 15 % of the
  visible width, the same share at any zoom (60 px of wheel delta per line,
  so a wheel sends multiples of 60 px).
- **Trackpad detection**: a delta that is not a whole multiple of 60 px (or
  below 60 px) is a trackpad and scrolls 1:1 with the fingers.
- **Reveal the playhead** (used by the go to start / end buttons): nothing
  happens while it is inside the view (with a 16 px margin); within half a
  view of the visible range the view scrolls just enough to show it with a
  40 px margin; further away the playhead is centred.
- **Go to start / Go to end** (#25): two icon buttons right after Play / Pause
  (Play stays the primary control), tooltips name the keys ("Go to start
  (Home)", German "Pos1"), disabled on an empty timeline. The View menu has
  the same two items. They, and Home / End in the editor, move the playhead
  and then reveal it.
- **No menu shortcut on Go to start / end**: a plain Home / End key
  equivalent would be taken by the native macOS menu before text fields and
  break Home / End while typing. The keys stay bound in the editor key
  handler, which text fields pre-empt where Slint handles the key. On Apple
  targets Slint text fields leave Home / End alone, so the inspector wrapper
  and the inline text editor swallow the keys there (ST-26, #25).
