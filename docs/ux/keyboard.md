# Keyboard map

Checked against the key handlers in `crates/app/ui/*.slint` (M8). "Cmd/Ctrl"
means Cmd on macOS and Ctrl on Windows. Rationale for the grid and timeline
keys: `docs/ux/decisions/keyboard-navigation.md`. Tests:
`crates/app/tests/ui/interaction.rs`.

## Everywhere

| Key | Action | Since |
|---|---|---|
| Cmd/Ctrl+N | New project | M8 |
| Cmd/Ctrl+O | Open project… (the project browser) | M8 |
| Cmd/Ctrl+S | Save now (projects also save automatically a moment after each change) | M8 |
| Shift+Cmd/Ctrl+S | Save a copy… (a file anywhere) | M8 |
| Cmd/Ctrl+E | Export video… (opens or brings back the export window) | M8 |
| Cmd/Ctrl+, | Settings | M8 |
| Cmd/Ctrl+Q | Quit (Windows also Alt+F4) | M8 |
| Cmd/Ctrl++ / Cmd/Ctrl+- | Zoom the timeline in / out; the playhead stays at the same place on screen (centred when it is off screen) | v0.4 |
| Cmd/Ctrl+0 | Zoom the timeline so the whole show fits | Audit |
| Tab / Shift+Tab | Move the keyboard focus through the controls | M1 |
| Menu key, Shift+F10 | Open the context menu of the focused clip, library item, project card or collage picture in the inspector | Audit |

These are menu shortcuts (shown next to the menu items) and use only
modifier combinations text fields do not, so typing is never affected. Undo,
redo, cut, copy, paste and select all are left to the focused control
first, so they edit text in a text field and clips on the timeline.

## Editor: playback and timeline

| Key | Action | Since |
|---|---|---|
| Space | Play / pause | M3 |
| K | Pause | M3 |
| L | Play | M3 |
| J | One second back | M3 |
| ← / → | One frame back / forward; with Shift ten frames | M3 |
| Home / End | Playhead to the start / end; the timeline scrolls to show it (also the transport buttons and View > Go to start / Go to end). In a text field they never move the playhead (on macOS they do nothing there: Slint text fields do not use them) | M3, #25 |
| ↑ / ↓ | Previous / next clip, playhead to its start (works anywhere in the editor) | M3 |
| Shift + ↑ / ↓ | Extend the clip selection | M3 |
| Cmd/Ctrl + ↑ / ↓ | Move the focus only | M3 |
| Enter (strip focused) | Toggle the focused clip | M3 |
| Alt/Option + ← / → | Move the selected clips one place earlier / later (one undo step) | M3 |
| Cmd/Ctrl+A | Select all clips | M2 |
| Cmd/Ctrl+X / C / V | Cut / copy / paste the selected clips; pasting puts the copies after the selection (or the clip under the playhead) and selects them; also in the Edit menu | Audit |
| Cmd/Ctrl+D | Duplicate the selected clips after the last of them (one undo step) | M8 |
| Cmd/Ctrl+G | Make a collage of the 2–6 selected photo and video clips (one undo step) | Collage |
| Shift+Cmd/Ctrl+G | Split the selected collage into one clip per picture | Collage |
| Delete / Backspace | Remove the selected clips (or the selected texts or songs) | M2 |
| Cmd/Ctrl+B | Split at playhead: cut the selected songs under the playhead (else every song there) into two (one undo step; also Edit menu and a song's context menu) | #37 |
| Cmd/Ctrl+Z | Undo (also while the library has the focus) | M2 |
| Shift+Cmd/Ctrl+Z, Ctrl+Y | Redo (also while the library has the focus) | M2 |
| Esc | Clear the selection; cancel a trim or drag in progress | M3 |
| T (clips selected) | Focus the transition picker in the inspector, opening its section (↑ ↓ to choose, Return to apply) | M4 |
| S | Snapping on / off: texts, songs and the playhead snap to photo and video edges on the timeline (also the toolbar button and View > Snapping) | v0.2 |
| Alt/Option+Cmd/Ctrl+C / V | Copy the look of the selected text / paste it onto the selected texts (one undo step; also in the Edit menu and a text's context menu) | v0.7 |
| Cmd/Ctrl+drag on the ruler | Move the playhead with snapping flipped | v0.7 |
| Cmd/Ctrl+T | Add a text over the clip at the playhead, as long as the clip (selected; typing replaces the placeholder) | M5 |
| Mouse wheel / trackpad over the timeline | Scroll the timeline sideways; one wheel notch = 15 % of the visible width at any zoom, a trackpad follows the fingers 1:1 (dragging never scrolls; it moves, trims or scrubs) | v0.4 |
| Alt/Option + mouse wheel / trackpad over the timeline | Zoom the timeline around the pointer | M8+ |
| Alt/Option + mouse wheel / trackpad over the monitor | Zoom the monitor out / in (10-100 % of Fit, also in transform mode); never changed automatically, not saved | v0.5 |
| Drag a clip (or one of several selected) | Move it / them in place; other clips stay | M8+ |
| Drag a clip past the middle of another clip | Reorder at the insert marker (Alt/Option + drag: reorder right away) | M8+ |
| Drag towards the edge of the timeline | Scroll the timeline while moving, trimming or dragging a transition or text | Audit |
| Trim fields in the inspector (video clip selected) | Type the start and end in the video (`1:02.50` or `3.5`); Enter or leaving the field applies | Audit |

## Editor: transform mode (#27)

While the monitor shows the transform handles (one photo clip selected, Transform on).

| Key | Action | Since |
|---|---|---|
| Transform button (monitor bar, or "Transform" in the Framing inspector) | Turn the handles on or off (no shortcut) | v0.4 |
| Double-click the picture in the monitor | Transform: a single photo clip or the collage cell under the pointer (a text box still edits its text; videos and titles do nothing) | v0.5 |
| Cell menu "Transform" (timeline cell submenu, inspector picture menu) | Transform that collage cell; disabled for video cells. The cell transform mode uses the same keys and drags as below; the cell outline shows which picture it is | v0.5 |
| Drag the picture | Move it; snaps to the frame centre and edges | v0.4 |
| Drag a corner | Zoom, aspect kept | v0.4 |
| Drag an edge handle | Crop that edge | v0.4 |
| Drag the round knob | Turn; snaps to 0 and 90 degrees | v0.4 |
| Hold Cmd (macOS) / Ctrl (Windows) while dragging | No snapping | v0.4 |
| Arrow keys | Nudge 0.5 % of the frame; Shift = 5 %; one undo step per key press | v0.4 |
| Esc, Return | Leave transform mode (also: playback starts, selection changes) | v0.4 |

## Editor: music and texts

| Key | Action | Since |
|---|---|---|
| Tab to the music lane, Enter / Space | Select every song (the inspector shows the music) | M5, #37 |
| Click / Shift+click / Cmd/Ctrl+click on a song | Select it / the range in time order / add or remove it | #37 |
| Drag a song, or its edges | Move it (with the selected songs) / trim its start or end; Cmd/Ctrl while dragging flips snapping; Esc cancels | #37 |
| Tab to the text lane, ← / → | Move the focus between texts in time order (the playhead follows) | M5 |
| ↑ / ↓ (text lane) | Previous / next text, selected, playhead to its start; Shift extends the selection, Cmd/Ctrl moves the focus only (as for clips) | Audit |
| Alt/Option + ← / → (texts selected, text lane) | Move the selected texts one frame earlier / later; with Shift ten frames (one undo step) | Audit |
| Cmd/Ctrl+A (text lane) | Select all texts | Audit |
| ↑ / ↓, Page Up / Page Down (duration field) | One step, ten steps longer / shorter; Enter applies what is typed, Escape puts the old value back | v0.7.0 |
| Shift+click on a text | Select the texts from the anchor to this one | Audit |
| Start field in the inspector (text selected) | Type when the text starts | Audit |
| Enter / Space (text lane) | Select the focused text; Enter again edits it in place | M5 |
| ← → ↑ ↓ (texts selected, preview clicked) | Nudge the selected texts by 0.5 % of the frame; with Shift 5 % | M5 |
| Enter (one text selected) | Edit the text in place on the preview | M5 |
| Esc (editing or dragging a text) | End editing / put the dragged text back | M5 |
| Cmd (macOS) / Ctrl (Windows) while dragging a text | This drag does not snap when snapping is on, and snaps when it is off. Holding it already at the press works too: a Cmd/Ctrl press on a selected text keeps it selected and drags it; a Cmd/Ctrl click without movement takes it out of the selection on release | v0.2 |
| (typing in a text field) | Letters, Space, Delete and arrows edit the text; editor keys wait until the field loses focus | M5 |

## Library

| Key | Action | Since |
|---|---|---|
| ← → ↑ ↓, Home / End, Page Up / Down | Move the focus; the selection follows | M3 |
| Shift + arrows | Extend the selection from the anchor | M3 |
| Cmd/Ctrl + arrows | Move the focus only | M3 |
| Space | Toggle the focused item (Space still plays in the editor) | M3 |
| Enter | Add the selection (or the focused item) to the timeline | M3 |
| Cmd/Ctrl+A | Select all items (library focused) | M2 |
| Esc | Clear the selection; cancel a drag | M3 |
| Esc (search field) | Clear the search | M1 |
| Enter / double-click on a folder | Open the folder | M8+ |
| Backspace, Alt + ↑ (items focused) | Up one folder | M8+ |
| F2 (folder focused) | Rename the folder (Enter keeps, Esc cancels) | M8+ |
| Delete (folder focused) | Delete the folder and everything in it from the library (asks first unless it is empty); Esc cancels the question | M8+ |

## Library pane: Texts tab (text gallery)

| Key | Action | Since |
|---|---|---|
| ← / →, Home / End (tabs focused) | Switch between Media and Texts | #16 |
| ← → ↑ ↓, Home / End (blocks focused) | Move the selection between blocks (↑ ↓ one row up or down, keeping the column across the category headings) | #16 |
| Enter, double-click | Add the selected block at the playhead in the first free text lane (one undo step) | #16 |
| Esc | Cancel a drag of a block; else clear the gallery selection | #16 |
| Drag a block onto the timeline | Add it where it is dropped; dropped on a text: restyle that text (or the whole selection when the text is selected) | #16 |

## Controls

| Key | Action | Since |
|---|---|---|
| Enter / Space | Activate the focused button, toggle, disclosure or status button | M1 |
| ← → ↑ ↓, Home / End | Choice groups, alignment group, colour swatches: move the selection | M3, M5 |
| Font field: type, ↑ / ↓, Enter, Esc | Filter the fonts, move through the list, pick, close and restore | M5 |
| Space / Enter on "Advanced" (export window) | Show or hide the advanced export settings | M6 |
| Space / Enter on an inspector section header | Open or close the section (several can be open) | Accordion |
| ← → ↑ ↓, Home / End (collage layouts) | Choose the previous / next layout; stops at the ends | Collage |
| ← ↑ / → ↓, Home / End (collage pictures) | Move the focus to the previous / next picture in cell order | Collage |
| Space / Enter (collage pictures) | Pick the focused picture; on another picture, swap the two | Collage |
| Esc (collage pictures) | Put a picked picture down without swapping; cancel a drag | Collage |
| Delete / Backspace (collage pictures) | Remove the focused picture from the collage | Collage |

## Dialogs and windows

| Key | Action | Since |
|---|---|---|
| Enter | Settings window: close. Export window: Export… (Close right after a finished export) | M3, M6 |
| Esc, Cmd/Ctrl+W (settings window) | Close the settings window (changes already apply) | M3 |
| Esc, Enter, Cmd/Ctrl+W (project settings window) | Apply what is typed and close | Audit |
| Esc, Cmd/Ctrl+W (export window) | Close the export window; a running export keeps going | M6 |
| Enter (generate music window) | Generate; with a result: Add to slideshow | #18 |
| Esc, Cmd/Ctrl+W (generate music window) | Close the window; a running generation keeps going, a result stays | #18 |
| Enter (Settings, API key field) | Save the ElevenLabs API key | #18 |
| ← → ↑ ↓ (crop area window) | Move the crop area by 1 % | Collage |
| Shift+← → ↑ ↓ (crop area window) | Resize the crop area by 1 % (keeps the shape when locked) | Collage |
| Shift while dragging a handle (crop area window) | Flip the shape lock for this drag | Collage |
| Alt/Option while dragging a handle (crop area window) | Resize from the centre | Collage |
| Enter / Esc, Cmd/Ctrl+W (crop area window) | Save / cancel, close (cancel) | Collage |
| Enter (remove objects window) | Remove (brushing) / Keep (result shown) | #28 |
| Esc (remove objects window) | Cancel a running removal, otherwise close | #28 |
| Cmd/Ctrl+W (remove objects window) | Close; kept passes are saved | #28 |
| Cmd/Ctrl+Z (remove objects window) | Undo the last brush stroke | #28 |
| `[` / `]` (remove objects window) | Smaller / larger brush | #28 |

## Project browser

| Key | Action | Since |
|---|---|---|
| ← → ↑ ↓ | Move the selection | M8+ |
| Enter / double-click | Open the project | M8+ |
| F2 | Rename (Enter keeps, Esc cancels) | M8+ |
| Cmd/Ctrl+D | Duplicate the selected project | Audit |
| Delete / Backspace | Delete… (asks first; Enter confirms, Esc cancels) | M8+ |
| Esc, Cmd/Ctrl+W | Close the browser | M8+ |
