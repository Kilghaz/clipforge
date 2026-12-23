# Manual checks

Things CI cannot verify. Run before tagging a milestone.

## Milestone 0

- [ ] `cargo run -p clipforge-app` opens a window with menu bar
      (File, Edit, View), the library panel on the left and the editor on
      the right. The divider resizes the panel (double-click resets it); the
      panel button / View menu hides it; the gear button opens Settings as
      a dialog (Escape closes it).
- [ ] Settings → Interface language → "Deutsch" switches all visible strings
      immediately, including the menu and the "System language" entry.
- [ ] Restarting the app keeps the chosen language.
- [ ] "System language" follows the OS language (German macOS/Windows shows
      German).
- [ ] macOS uses the Cupertino style, Windows the Fluent style.
- [ ] File → Quit closes the app cleanly (no log errors).
- [ ] The packaged `.dmg` from CI artefacts mounts, the app starts after the
      one-time Gatekeeper "Open Anyway" (see README), and
      `codesign --verify --deep --strict ClipForge.app` reports "valid on disk".
- [ ] The NSIS installer from CI artefacts installs and starts on Windows
      after the SmartScreen "Run anyway".

## Milestone 1

- [ ] Dragging files or folders from Finder/Explorer onto the window shows the
      blue drop overlay; releasing imports them (one import for the whole drop).
- [ ] Add folder… with a few hundred photos: rows appear immediately, the
      thumbnails fill in within seconds, scrolling stays smooth.
- [ ] Search, type filter and sort react instantly; the item count is right.
- [ ] Clicking a cell shows details and a larger preview in the inspector;
      HDR videos show the HDR badge.
- [ ] An iCloud Drive file that is not downloaded shows the cloud badge and
      "Not downloaded"; no download is triggered by scrolling or selecting.
- [ ] Remove from library removes the item, the file stays on disk.
- [ ] Show in folder opens Finder/Explorer with the file selected.
- [ ] Restarting the app keeps the library and shows cached thumbnails at once.
- [ ] `CLIPFORGE_IMPORT=/path/to/folder cargo run -p clipforge-app` imports at
      startup (developer shortcut).

## Milestone 2

- [ ] Library panel → "Add all" with ~200 photos: clips appear with
      thumbnails, the preview shows the first photo. Double-click adds one.
- [ ] The ▴ button in the library panel opens the details of the selected
      item (Show in folder, Remove).
- [ ] Library selection: click, shift-click range, Cmd/Ctrl-click toggle,
      and a rubber band dragged from empty space between cells (shift or
      Cmd/Ctrl while starting the band adds to the selection). "Add N to
      timeline" reflects the count.
- [ ] Drag one or more selected library cells onto the timeline: a badge
      follows the pointer, turns blue over the strip, the accent-coloured marker shows
      the insertion point, and releasing inserts the photos there.
- [ ] Dragging the divider resizes the library panel smoothly without the
      panel jittering or thumbnails flickering.
- [ ] Click, shift-click and Cmd/Ctrl-click select clips as expected;
      Cmd/Ctrl+A selects all; Delete removes; Cmd/Ctrl+Z / Shift+Cmd/Ctrl+Z undo/redo.
- [ ] Drag a clip (or a selection) to a new position; the accent-coloured marker
      shows the drop point.
- [ ] With nothing selected, the inspector shows "Nothing selected" and its
      "Select all clips" action; with a selection, the duration slider
      changes only those clips, in one undo step.
- [ ] Cross dissolve applied to all: clips overlap in the strip; scrubbing
      through an overlap shows the blend; Space plays the show.
- [ ] Fit "Fill frame" crops a portrait photo in a landscape project;
      switching the project to 9:16 re-renders the preview.
- [ ] Save, quit, restart: the autosaved project comes back; Open loads a
      saved `.clipforge.json`.
- [ ] Export… Full HD, Better, YouTube: progress advances, the MP4 plays in
      QuickTime/VLC with the right durations and transitions; Cancel leaves
      no file behind.

## Milestone 3

- [ ] Add a video from the library (double-click / drag): the clip shows a
      ▶ badge, its natural duration and a frame in the preview when scrubbed.
- [ ] Space / L plays with sound; K pauses; J jumps back a second; ←/→ step
      one frame (Shift: ten); Home returns to the start. Audio stops on pause
      and on scrubbing.
- [ ] Drag the right edge of a video clip: the edge stays exactly under the
      pointer (later clips move along) until the end of the video; the left
      edge likewise, with the clip's right edge staying put and the gap
      closing on release. The preview shows the new first/last frame, the
      duration updates live, release trims in one undo step, Escape during
      the drag restores the original length.
- [ ] Inspector shows Mute and Volume for video selections; muting removes the
      ▶ badge's sound icon and the exported file has no audio for that clip.
- [ ] A dissolve between two videos plays both pictures blended; the export
      cross-fades the sound as well.
- [ ] Export with videos: the MP4 has an AAC track in sync with the picture
      (check a clap or a beat against the frame in a player).
- [ ] 4K HEVC iPhone clip: scrubbing responds within ~0.2 s and playback is
      smooth on the Mac; note the frame rate on Windows.

## Design guide pass (ADR-0009)

- [ ] The whole UI is dark on both platforms; no light widgets appear.
- [ ] Every icon-only button shows a tooltip after a short hover; no emoji
      glyphs remain anywhere.
- [ ] Empty library and empty timeline show the empty-state text with a
      working primary action.
- [ ] Settings and export windows: Escape closes them (a running export keeps going);
      button order is `[Primary] [Cancel]` on Windows and reversed on macOS.
- [ ] Library cells and timeline clips: hover tint, accent selection ring;
      video trim handles brighten on hover.
- [ ] Drag ghost shows an icon and "{n} items" and turns accent-coloured over
      the timeline; the timeline shows a tinted drop zone.
- [ ] German: all new strings translated, nothing truncated in the inspector
      or the library action bar at the minimum window width.
- [ ] Icon-only buttons: icon centred, hover and pressed tints visible,
      keyboard focus ring visible when tabbing; duration presets readable when
      selected.

## Component audit pass (2026-09-24)

- [ ] Duration presets, framing, orientation, export resolution and quality
      are choice groups: one Tab stop each, Left/Right (or Up/Down) move the
      selection, the selected option shows the focus ring.
- [ ] Library: Ctrl/Cmd+A selects everything, Esc clears the selection, Esc
      during a drag abandons it; the × in the action bar clears too.
- [ ] Timeline: Esc clears the clip selection; End jumps to the end.
- [ ] Dialogs: Enter triggers the primary action (Export…, Close); the
      Settings entry is disabled while the export dialog is open.
- [ ] Search: clear button hidden when disabled; the field dims when disabled.
- [ ] Library empty state does not appear while a scan/import is running;
      "no results" offers "Clear search and filter" and names the type filter
      when the search box is empty.

## Milestone 4

- [ ] Transition picker lists 13 kinds; each plays as named in the preview
      (scrub through an overlap): dissolve, fades through black and white,
      slides and wipes in all four directions, zoom from the centre.
- [ ] With all clips selected (Cmd/Ctrl+A), choosing a transition or motion
      changes every clip in one undo step; changing the transition length
      keeps each clip's own kind.
- [ ] "Shuffle motion" gives neighbouring clips
      different kinds, report "Shuffled … on N clips/photos" in the transport
      bar for ~5 s, and undo in one step. Each click gives a new mix.
- [ ] Motion section appears only when photos are among the targets; with
      a mixed selection it says "Applies to photos only". Videos never move.
- [ ] Ken Burns: zoom in/out and pans are smooth, start and stop softly and
      never show a black edge; the export matches the preview.
- [ ] The first clip plays its transition in from black (white for the white
      fade); a slide pushes the first photo in over black.
- [ ] A transition longer than half of a neighbouring clip shows "Shortened
      where clips are too short" under the duration slider.
- [ ] `T` jumps to the transition picker; ↑ ↓ change it; Return applies.
- [ ] Timeline: moving photos show the move badge; every transition shows a
      tinted overlap with a thin edge that is visible on bright and dark
      pictures; badges are not hidden under the next clip.

## Keyboard access to grid and timeline (2026-09-25)

- [ ] Tab from the sort button lands in the library grid; a white focus ring
      appears on the entry item (last focused, else first selected, else first).
      Clicking a cell hides the ring; the next arrow key shows it again from
      the clicked cell.
- [ ] Arrows move focus and selection; Shift extends; Ctrl/Cmd moves the ring
      only; Space toggles; Page Up/Down jump by visible rows; the focused row
      scrolls into view at both ends of a long library.
- [ ] Enter in the grid adds the selection to the timeline.
- [ ] ↑/↓ anywhere in the editor select the previous/next clip, move the
      playhead to its start, and scroll the strip to keep the clip visible.
      ←/→ still step frames after clicking a clip.
- [ ] Alt/Option+←/→ moves the selected clips by one place; Cmd/Ctrl+Z undoes
      each press separately.
- [ ] Tab reaches the timeline strip; Enter toggles the focused clip.
- [ ] VoiceOver / Narrator announce the grid and strip as lists, items with
      their selected state, clips with duration and "muted".

## Milestone 5

- [ ] Library → select an audio file and "Add to timeline" (or double-click,
      or drag it onto the timeline): the song appears on the music lane, not
      as a clip; photos in the same selection become clips; one undo removes
      both.
- [ ] "Add music…" (lane, Music inspector or Edit menu) picks audio files;
      they are imported and appear as songs a moment later ("Added N songs").
- [ ] The lane shows songs where they sit on the clips' time scale; with
      Loop on, the songs repeat (dimmed) from the end of the last song until
      the show ends; the lane darkens at every fade in and out.
- [ ] Clicking a song selects it and the inspector shows Songs (in timeline
      order, Remove per row), Volume, Fades, Length; Escape, a clip click or
      empty lane / strip space leaves it. Tab reaches the lane; Enter
      selects every song. Delete removes only the selected songs.

### Moving and cutting songs (#37)

- [ ] Shift-click selects a range of songs in time order; Cmd/Ctrl-click
      adds a song, a second Cmd/Ctrl-click (without dragging) removes it.
- [ ] Drag a song into an empty part of the lane: it plays there, the gap
      before it is silent (preview and export). Drag it past the end of the
      show: it stays, shaded, and is silent.
- [ ] Drag a song onto another: the overlap shows an X and the music
      crossfades across it. Drag a third song onto the overlap: it stops
      where a third song would join.
- [ ] Drag a song's edges: start and end trim, never beyond the song's own
      start or end; the inspector shows the trimmed length.
- [ ] With snapping on, edges snap to photo and video edges, the playhead
      and other songs' edges (pink guide); Cmd/Ctrl while dragging flips
      snapping; Esc during a drag or trim puts the song back.
- [ ] Cmd/Ctrl+B, Edit > Split at playhead and the song's context menu cut
      the song under the playhead in two; playback across the cut sounds
      unchanged (also inside a crossfade). Disabled with no song under the
      playhead.
- [ ] Each move, trim, split and remove is one undo step.
- [ ] Drop audio from the library on the music lane: an accent marker shows
      where; the songs start there (after the last song if three would play
      at once). "Add music…" puts songs after the last song.
- [ ] "Fit slideshow to music" ends the show with the last song (gaps and
      trims counted). Loop on: the whole arrangement repeats from the last
      song's end. Every song fades in and out at its own ends, except where it crossfades.
- [ ] A project saved before #37 opens with its songs back to back and
      sounds as before, except that every song now fades at its own ends.
- [ ] Zoom in all the way and scroll along a long song: the lane stays its
      colour (no black), the title sits at the song's start, the edges trim
      only at the song's real ends, and dragging still moves the song.
- [ ] Playback: music plays from the playhead, fades in and out, and gets
      quieter under a video clip with sound (Lower under video sound);
      the export has the same mix.
- [ ] "Fit slideshow to music" makes the show as long as the songs (videos
      and title cards keep their length); the read-out shows the two lengths.
- [ ] Text track: the toolbar T button, Cmd/Ctrl+T, Edit → Add text and a
      double-click on the empty text lane add "Your text" at the playhead,
      selected, with the text field open on the preview; typing replaces it.
- [ ] On the preview: drag a text to move it (snaps to the centre lines with
      a guide), side handles change its width, corner handles its size;
      each drag is one undo step and Escape during a drag puts it back.
      Double-click (or Enter) edits in place with the same font; Escape or a
      click outside ends editing; one Cmd/Ctrl+Z undoes the typing session.
- [ ] Arrows nudge the selected text; Delete removes it; clicking empty
      preview space deselects.
- [ ] On the text lane: drag a text block to move it in time, its edges to
      trim it; overlapping texts stack into rows.
- [ ] Inspector: text; font field lists installed and bundled fonts, each in
      its own font, filters while typing (↑/↓, Enter, Esc); size in pt
      (number field); bold, italic, underline; alignment icons; colour,
      shadow, box behind text and its colour, duration, animation in and out
      (fade, slides, wipes, zoom) — all update the preview at once and apply
      to all selected texts.
- [ ] A project using a font that is not installed opens with the default
      font instead (no crash, no missing text).
- [ ] Texts animate in the export exactly as in the preview; texts stay on
      top of clip transitions.
- [ ] Opening a project saved with captions shows them as texts.
- [ ] "Add opening title" inserts a black colour card and a large text over
      it with the text field open; "Add closing card" does it at the end.
      Colour cards take a background colour and hide framing and motion.
- [ ] German: every new string translated; song counts say "Musikstücke";
      nothing is cut off in the inspector at 900 px.

## Milestone 6 — HDR and export

- [ ] With an iPhone HLG video on the timeline the preview looks natural
      (not flat, not clipped); highlights roll off softly.
- [ ] Export dialog: the HDR switch is off and disabled without HDR videos
      (caption says why); with one it can be turned on; the summary line
      switches to HEVC and the size changes with quality and resolution.
- [ ] HDR export plays in HDR on an iPhone / Mac (QuickTime shows "HDR"),
      photos and texts look like in the SDR export, not glaring.
- [ ] SDR export of the same timeline: HLG video looks like the preview.
- [ ] Advanced: codec, frame rate, bitrates and file format change the
      summary; HDR locks the codec, YouTube locks MP4; a MOV export opens in
      QuickTime.
- [ ] Export opens its own window (title "Export video"); the editor stays
      usable next to it; Export… again brings the same window to the front.
- [ ] During an export: closing the window (Close, Esc, Cmd/Ctrl+W, title
      bar) keeps the export going; the toolbar shows the percentage; editing
      and playback keep working; clicking the toolbar button brings the
      window back with progress and time left.
- [ ] Quitting via the main window also closes the export window.
- [ ] After the export: toolbar shows "Exported"; the dialog says where the
      file is and "Show in Finder / Explorer" selects it.
- [ ] Cancel export removes the partial file.
- [ ] Making the export window small scrolls its content; the buttons stay
      visible; toggling Advanced resizes the window to fit.

## Milestone 7 — Windows parity

- [ ] OneDrive "Files On-Demand" folder (online-only files): import shows
      the cloud badge and reads nothing; "Download {n}" in the selection bar
      downloads them with progress and Cancel; afterwards thumbnails appear
      and the files can go on the timeline.
- [ ] Same with iCloud for Windows and macOS iCloud Drive (optimised
      storage); on macOS the `.icloud` stubs download too.
- [ ] Adding a cloud-only file to the timeline says it is not downloaded yet.
- [ ] "Free up space" on a timeline file, then Export: the window says the
      file will be downloaded; the export works.
- [ ] Windows without "HEVC Video Extensions": export with HDR or HEVC shows
      the Store hint and the button opens the Store page; with the extension
      installed the hint is gone.
- [ ] Windows title bars (main and export window) are dark even with the
      light Windows theme; same on macOS in light mode.
- [ ] Export on a PC with NVIDIA / Intel / AMD graphics uses the hardware
      encoder (the export report names it); on a PC without, it falls back
      to software without an error.

## Milestone 8 — Hardening

- [ ] Edit a project, wait 3 s, kill ClipForge (Activity Monitor / Task
      Manager, "Force quit"). Start again: the edits are back, the title and
      "•" are as before, and the InfoBar "ClipForge quit unexpectedly" shows;
      closing it keeps it closed. Save writes to the original file.
- [ ] Quit normally, start again: the same project, no InfoBar.
- [ ] After a real crash (panic), "Show crash report" selects a
      `crash-*.log` in the data folder that names the version and error.
- [ ] A broken video on the timeline (e.g. a truncated .mov): the preview
      shows the placeholder, the status line names the file, the app stays
      responsive; the export finishes and its result names the video.
- [ ] Replace `library.sqlite` in the data folder with garbage and start:
      the app opens, the library panel explains, "Show old file" selects
      the moved file; re-adding a folder works.
- [ ] Soak, engine: `CLIPFORGE_SOAK_MINUTES=480 cargo nextest run --release
      -p clipforge-export --test soak --run-ignored all --no-capture`
      passes; `target/soak.csv` shows memory flat after the first hour and
      no child processes left over.
- [ ] Soak, app: leave ClipForge playing a long project on loop for hours
      while editing now and then; memory in Activity Monitor / Task Manager
      stays flat, playback stays smooth, quitting is instant.
- [ ] VoiceOver (macOS, Cmd+F5) / Narrator (Windows, Ctrl+Win+Enter): the
      toolbar buttons, library cells, timeline clips and inspector controls
      are read with their names; the crash InfoBar and the export progress
      are announced when they change.
- [ ] Tab through the whole window: every stop shows a focus ring.
- [ ] Settings opens as its own window (gear, File > Settings…, Cmd/Ctrl+,)
      that can be moved; changing the language applies at once; Esc,
      Cmd/Ctrl+W and the title bar close it; quitting from the main window
      also closes it.

## Timeline editing, round 2 (2026-09-29)

- [ ] Two texts in different lanes: dragging one sideways keeps its lane;
      it stops at a neighbour in the same lane; dragging up / down moves it
      to another lane when there is room. Upper lanes are drawn on top in
      the preview.
- [ ] Right-click empty text track: "Add text here" adds a text at the
      pointer in that lane. Right-click a text: "Move to lane above / below"
      (disabled at the edges) and "Remove text".
- [ ] Right-click a clip that is not selected: it becomes the selection,
      the menu shows "Select all", "Remove from timeline", "Remove gaps".
      Right-click empty strip space: "Select all" only.
- [ ] Drag any edge of any clip (photo, video, colour card, next to a
      crossfade or not): only that edge moves; no other clip moves. A
      shortened crossfade stays a shorter crossfade, then a gap. Photos
      stop at 0.5 s, videos at their source, extensions at half the
      neighbour.
- [ ] Zoomed far out, clips are drawn at their true length (no minimum
      width); trimming a tiny clip never moves later clips.
- [ ] Drag a clip: it moves in place; with several selected, all move
      together; it stops at a neighbour. Keep dragging past the middle of
      the neighbour: the insert marker appears and dropping reorders.
      Esc during any drag puts everything back.
- [ ] Drag a crossfade's end line: the previous clip gets longer or
      shorter, the crossfade follows, nothing else moves. After a gap the
      line changes only the fade from black.
- [ ] "Remove gaps" on a selection re-attaches the clips with their
      transitions in one undo step.
- [ ] Clip and music volume sliders stop at 100 %; old projects louder
      than 100 % open at 100 %.
- [ ] Alt/Option + wheel over the timeline zooms around the pointer.

## Library organisation (2026-09-29)

- [ ] New folder (breadcrumb bar button or right-click on empty space):
      a "New folder" tile appears with its name selected; type, Enter.
      Double-click opens it; the breadcrumb shows the path; clicking
      "Library" goes back; Backspace goes up one level.
- [ ] Drag items onto a folder tile or a breadcrumb segment: the target
      highlights; on release the items move there. Right-click > Move to
      folder does the same. Delete folder: its items move up, nothing is
      lost. Imports made inside a folder land in it.
- [ ] Tags button: create "Family" (red); right-click items > Tags >
      Family ticks them; dots show on the cells; tick Family in the flyout:
      only tagged items show (also from subfolders), a chip shows the
      filter; × on the chip clears it.
- [ ] Items on the timeline show the check badge; "Unused only" hides them
      and they come back when removed from the timeline.
- [ ] List view: rows with thumbnails and columns; clicking "Date" /
      "Name" / "Size" headers sorts, again reverses; narrowing the panel
      drops columns from the right.
- [ ] Inspector: edit the capture date (date, then time); the value shows
      "(edited)", sorting follows, "Use the date from the file" restores.
      Rotate right turns the thumbnail and the clip in the timeline and the
      export; undo in the editor restores the clip.
- [ ] Watched folders: add a photo to an imported folder while the app
      runs: it appears within a few seconds; delete one: it shows "File
      missing"; put it back: the badge goes. Settings lists the folders;
      "Stop watching" keeps the items. Unplug a drive with an imported
      folder and restart: nothing is marked missing.

## Projects (2026-09-29)

- [ ] First start (or after File > Close project): the Projects window
      shows; "New project" gives an empty editor. Add clips: a few seconds
      later the project appears in File > Open with its cover.
- [ ] Quit and start again: the last project opens directly. Delete it in
      the browser (confirmation names it) and restart: the browser shows.
- [ ] Inspector > Project: type a title (the toolbar follows, undo works);
      the event date suggests the earliest photo date "(from the photos)",
      pick another date, clear it again. "Created …, edited …" shows.
- [ ] Browser: search by title, sort by last edited / event date / title /
      created; rename with F2 (also the open project), duplicate, show in
      folder; "Open a file…" copies an outside project in.
- [ ] Save a copy… writes a file elsewhere; the open project stays in the
      projects folder. Export suggests "<title>.mp4".
- [ ] Settings and Projects stay above the main window when you click the
      main window, but not above other apps; closing them with the title
      bar button and reopening works; on macOS they do not pop back up
      when the main window is clicked after closing.
- [ ] The window title shows "<project title> – ClipForge" and follows a
      rename.
- [ ] With a file dialog open (Add files…, Save a copy…, Export…), wait a
      few seconds: no crash, the library keeps updating after it closes.

## About (2026-09-30)

- [ ] macOS (packaged app): ClipForge > About ClipForge shows the icon,
      version, copyright and the credits (German with a German system).
- [ ] Windows: Help > About ClipForge opens the About window above the
      main window; Esc closes it.
- [ ] Help > Third-party licences opens the licence report in the browser
      (packaged app); Settings no longer has an About section.

## Editor bars (2026-09-30)

- [ ] The toolbar has no Undo / Redo / Add text / Export / Settings
      buttons; Cmd/Ctrl+Z, Shift+Cmd/Ctrl+Z, Cmd/Ctrl+T, Cmd/Ctrl+E and
      Cmd/Ctrl+, work, and the menus list them.
- [ ] Timeline bar: the six icon buttons sit in the middle; Remove and
      Remove gaps are disabled with nothing selected; Remove gaps is enabled
      once the selection has gaps; the three adding buttons add an opening
      title, a closing card and a text.
- [ ] 900 px window with the library open: the bar fits, the inspector is
      fully visible; the adding buttons are hidden (Edit menu has them).
- [ ] File > Project settings… opens its own window above the main
      window; title, event date and orientation apply at once and undo in
      the editor.

## Motion (2026-09-30)

- [ ] Inspector sections slide open and closed (about a fifth of a second),
      the chevron changes smoothly; nothing stutters in a long inspector.
- [ ] View > Hide library slides the panel out, Show slides it in; dragging
      the divider still follows the pointer without lag.
- [ ] The library's details strip slides open and closed.
- [ ] Selecting a text, the music, then a clip fades the inspector in.
- [ ] macOS System Settings > Accessibility > Display > Reduce motion (or
      Windows "Animation effects" off), then restart: everything switches
      at once.

## Inspector accordion (2026-09-30)

- [ ] Every inspector section (clip, text, music) opens and closes from its
      header by click and by Enter / Space; several stay open at once.
- [ ] A closed section shows its value on the right (duration, transition,
      motion …) and follows changes made elsewhere (timeline trim).
- [ ] Selecting another clip, text or the music keeps which sections are
      open; Tab skips the controls of closed sections.
- [ ] T opens "Transition into clip" if it is closed and focuses the picker.
- [ ] German: the summaries fit next to the titles or elide.

## Collages and crop areas (2026-09-30, crop area 2026-12)

- [ ] Select three clips (one of them a portrait photo), press Cmd/Ctrl+G:
      one collage takes the first clip's place and transition; the portrait
      sits in the tall cell; Cmd/Ctrl+Z brings the three clips back.
- [ ] The inspector shows the Collage section: every layout tile applies at
      once, the name under the tiles follows; the preview updates.
- [ ] Click a picture, then another: they swap. Drag a picture onto another:
      the ghost follows the pointer, the target lights up, they swap. Each
      swap is one undo step.
- [ ] A collage with a 3 s video cannot be made longer than 3 s (slider and
      trim handle stop); the video plays from its start, silently, in
      preview and export; the music is not lowered under it.
- [ ] Library: right-click 2–6 photos or videos > Add as collage appends a
      collage; with 1 or 7 items the entry is disabled.
- [ ] Open the crop area window in the running app (`cargo run -p
      clipforge-app`, library photo > Crop area…): the rectangle and all 8
      handles are visible; drag, Shift/Alt, arrows, Whole photo, Remove,
      Save, undo. A collage cell and "Fill frame" with that photo keep the
      whole area in view; Cmd/Ctrl+Z in the editor restores the old area;
      the details panel says "Set".
- [ ] Turn the photo in the library afterwards: the crop area turns with
      it (reopen the window to check).
- [ ] Export a project with a collage of photos and videos: the file plays,
      cells match the preview, no video audio from the collage.
- [ ] Windows (Fluent): the crop area window's button order is Save, Cancel;
      the German layout names fit under the tiles.
- [ ] Crop area… opens its own window above the main window; clicking the
      main window does not hide it; its close button cancels; nothing in it
      scrolls.
- [ ] Timeline bar "Add collage" (and Edit > Add collage) inserts an empty
      collage after the clip under the playhead; drag photos from the
      library onto its Pictures canvas: the canvas lights up, they land
      before the cell under the pointer, the layout follows.
- [ ] Library right-click > Add to collage appends to the selected
      collage; disabled without a selected collage or without room.
- [ ] The × on a cell (or Delete) removes the picture; removing the last
      one leaves "Drop photos or videos here"; Cmd/Ctrl+Z brings it back.

## Audit fixes (2026-10-01)

- [ ] Move, trim, remove and reorder clips under captions: each caption stays
      over its picture; Cmd/Ctrl+Z puts clips and captions back in one step.
      Drag a caption elsewhere: it now follows the clip under its new place.
- [ ] The menus show their shortcuts (Cmd on macOS, Ctrl on Windows); typing
      in a text field never triggers them; Cmd/Ctrl+Z works with the library
      focused.
- [ ] Menu key / Shift+F10 opens the context menu at the focused clip,
      library item and project card.
- [ ] Trim fields: type `0:01.50` / `1,5`; Enter applies; a wrong entry puts
      the old value back.
- [ ] Quit (Cmd/Ctrl+Q, the window's close button) during an export asks;
      "Keep exporting" returns, "Cancel export and quit" stops the encode
      (no ffmpeg left in Activity Monitor / Task Manager) and quits.
- [ ] Deleting the open project in the browser: it does not come back.
- [ ] With 300 clips: Cmd/Ctrl+0 fits the show, Cmd/Ctrl++ / - zoom; the
      ruler labels stay readable; dragging a clip to the edge scrolls;
      playing pages the strip along with the playhead.
- [ ] Sort selected clips by date / Reverse selected clips reorder only the
      selected clips' places, one undo step each.
- [ ] Cut, copy and paste clips (also into another project): pasted clips
      land after the selection and are selected.
- [ ] Library > Show in timeline selects and reveals the clips using the
      item.
- [ ] Text lane: ↑/↓ moves between texts, Alt+←/→ moves them in time, Ctrl+A
      selects all texts; arrows nudge in the frame only after clicking the
      preview. A new text looks like the one added last.
- [ ] A click on empty strip space clears the selection; a drag there scrubs
      and keeps it.
- [ ] Export, project settings and crop area windows stay above the main
      window; Esc and Cmd/Ctrl+W close them after applying what was typed.

## Milestone v0.2 (2026-10)

### Text snapping (#7)

- [ ] macOS and Windows: drag a text near a photo edge: it lands on the
      edge, a pink guide shows across the timeline, gone when moved away
      and on release. Trim each text edge near a clip edge: that edge
      snaps, the other stays. Drag three selected texts: the group snaps on
      the nearest edge, spacing kept. Far zoomed out the nearest edge wins.
- [ ] Snapping off (toolbar, View > Snapping, S all agree): whole-frame
      moves, no guide. Cmd (macOS) / Ctrl (Windows) inverts snapping during
      a drag, also when held before the press on an already selected text
      (it stays selected and moves). A Cmd/Ctrl click without movement
      takes the text out of the selection on release.
- [ ] Cmd/Ctrl+Z undoes a snapped move in one step. Esc during a drag puts
      the text back and hides the guide. Restart: the choice is remembered.

### No console window on Windows (#8)

- [ ] Windows, release build (installed from the NSIS installer or cargo run --release): only the ClipForge window opens, no console.
- [ ] Import a folder with photos and videos, scrub the preview, play, export a short video: no console window flashes up at any point.
- [ ] From PowerShell: $env:RUST_LOG="info"; & "$env:LOCALAPPDATA\ClipForge\clipforge.exe" prints log lines in that window (they may mix with the prompt).

### App icon on Windows and macOS (#9)

- [ ] Windows, after a fresh NSIS install (or with the icon cache cleared): the ClipForge icon with transparent corners, crisp at small sizes, shows in Explorer (`clipforge.exe` in the install folder).
- [ ] Windows: the same icon in the taskbar.
- [ ] Windows: the same icon on a pinned taskbar entry.
- [ ] Windows: the same icon in the Start menu.
- [ ] Windows: the same icon on the desktop shortcut.
- [ ] Windows: the same icon in the window title bar.
- [ ] Windows: the same icon in Alt+Tab.
- [ ] Windows: the same icon on the installer itself.
- [ ] macOS: Dock icon with transparent corners, no white square.
- [ ] macOS: Finder shows the icon on the `.app` and on the `.dmg`, transparent corners, no white square.
- [ ] macOS: the About window shows the icon, transparent corners, no white square.

### German texts in the Windows installer

- [ ] Windows, installer started in German (language selector or German Windows) with ClipForge already installed: the "already installed" page shows a German header, explanation and the two options "Komponenten hinzufügen/neu installieren" and "ClipForge deinstallieren"; umlauts are correct.
- [ ] Windows, German installer over an older version: the options read "Vor der Installation deinstallieren" and "Nicht deinstallieren".
- [ ] Windows, German installer: the "Desktopverknüpfung erstellen" checkbox on the finish page and the "Anwendungsdaten löschen" checkbox in the uninstaller have text.

### Picture menu in collages (#10)

- [ ] Inspector right-click on a picture: focus ring, menu with the eight items, a picked cell stays picked. Crop area… on a photo opens the crop area window and the cell shows the new crop; disabled on a video. Rotate left/right turns only that cell (the picture in the library and in other clips stays as it was). Transform opens the cell's transform mode (disabled on a video). Tags toggles on that picture only. New tag… shows the picture in the library and opens the tag popup. Show in library clears search and filters, opens its folder, selects and scrolls to it, shows a hidden library. Show in folder opens Finder / Explorer at the file. Remove from collage = ×. Menu key / Shift+F10 opens the menu at the focused cell.
- [ ] Timeline: right-click a miniature cell of a collage clip, the clip menu has a submenu named after the picture with the same items. Right-click an empty cell: the plain clip menu.

### Text lanes while dragging (#11)

- [ ] macOS and Windows: add several texts in higher lanes, remove texts until one is left, drag it along its lane and up and down: no flicker, at most one extra lane while dragging below the last lane, no empty lanes after release; Cmd/Ctrl+Z restores lanes exactly; press Delete or Cmd/Ctrl+Z during a drag: the release afterwards changes nothing and nothing breaks.

### Timeline thumbnails (#12)

- [ ] An off-centre crop area in a tall collage cell and in a Fill frame clip: card and inspector slot show the whole area; a Fit inside clip shows bars. A single clip rotated by 90° shows turned on its timeline card (only visible in the running app), and keeps the area. Collage cells carry their own turn and transform (#34): a picture rotated in the library shows turned in a collage it is added to, and a cell turned in the collage shows turned on the card and in the inspector's collage slot. Change the crop area, framing or rotation: the cards update at once. Zoom in and out of a long show: stays smooth.

### Text animations (#16)

- [ ] Inspector "Animation in" and "Animation out" list None … Zoom as before, then Zoom out, Pop, Bounce, Drop, Rise, Spin, Stretch, Blur, Flicker, Glitch, then Typewriter, Letter by letter, Letter pop, Word by word, Line by line; the list scrolls and arrow keys walk it. German labels in German.
- [ ] Each new animation as entrance and as exit on a two-line text with and without a box: scrubbing and playing show the motion; the exit plays the entrance backwards (Typewriter erases from the end); the duration slider changes its length; a boxed text keeps its box whole while letters / words / lines move.
- [ ] Export a short show with several new animations (once on a GPU machine, once with `CLIPFORGE_RENDERER=cpu`): the video shows the same motions at the same moments as the preview.
- [ ] A project saved before the change opens with every text moving as before.

### Text gallery (#16)

- [ ] Library pane: Media and Texts tabs in the header; Tab reaches them, ← / → switch; the Media tab keeps its scroll position and selection after a round trip.
- [ ] Texts tab: 19 blocks under Titles, Captions, Lower thirds, Credits, Effects; the stills appear within a moment; the names and sample wording follow the language (switch to German in Settings while the tab is open).
- [ ] Pointing at a tile plays its entrance, a hold and its exit in a loop; leaving it shows the still again; with the keyboard the selected tile plays while the grid has the focus. The app stays fluent while a tile plays.
- [ ] Double-click and Enter add the block at the playhead in a free lane, selected, with its look, place, animations and length; Cmd/Ctrl+Z removes it in one step.
- [ ] Drag a block onto empty timeline space: the ghost turns accent and says "Add text"; the text starts and ends with the clip under the pointer (over a gap: at the pointer's time, snapping to clip edges when snapping is on) in the lane under the pointer if free, else in a free lane; one undo removes it. Dropping outside the timeline or pressing Esc during the drag does nothing.
- [ ] Drag a block over an unselected text: only that text is outlined, the ghost says "Apply to 1 text"; dropping restyles it and keeps its wording, start, length and lane. Over a selected text: every selected text is outlined and restyled. One undo step each.
- [ ] Select texts, select a block, "Apply to N texts" restyles them all in one undo step; without a selected text or block the button is disabled and reads "Apply to selection".
- [ ] Edit a text added from the gallery (move, retype, restyle, change motion): the gallery tile does not change.
- [ ] Narrow pane (280 px) and German: two columns, the footer button fits, the hint wraps.

### Releases (#13, after the merge to main)

- [ ] The first push to main after the merge creates the pre-release `v0.2.0` with four assets: `.dmg`, `.exe`, `THIRD_PARTY_LICENSES.html`, `SHA256SUMS.txt`.
- [ ] `sha256sum -c SHA256SUMS.txt` passes on the downloaded assets.
- [ ] A docs-only push to main creates no release.
- [ ] The next `fix` push creates `v0.2.1`, the next `feat` push `v0.3.0`.
- [ ] The installed app's About dialog shows the release version.
- [ ] The release notes link the ffmpeg source code.
- [ ] A pull request run has no `release-plan` or `publish` job.

### Generate music with ElevenLabs (#18, needs a real API key on a paid plan)

- [ ] No key stored: the music lane (empty), the Music inspector and Edit > Generate music… each open the same window with "API key needed"; "Open Settings…" opens Settings; Generate is disabled.
- [ ] Settings > Music generation: paste the key, Save key (or Enter): "API key ••••xxxx" shows; quit and restart: still set; the key is in Keychain Access (macOS, "ClipForge") / Credential Manager (Windows); `settings.json` and the saved `.clipforge` project do not contain it. Change replaces it, Remove removes it (the window says the key is needed again).
- [ ] A 1-minute show: the window says "One track of 1:00"; a 12-minute show: "3 tracks of about 4:00 each, 12:00 in total". Add or remove clips with the window open: the line follows.
- [ ] Generate with "calm piano, warm, slow": progress runs, editing the timeline meanwhile works, closing the window keeps it running and the status line says when it is ready; Cancel generation stops it and leaves no file in the data folder's `generated-music`.
- [ ] Result: play / stop each track, the timeline stops while a track plays; Add to slideshow puts all tracks on the music track in order and in the library, Cmd/Ctrl+Z removes them in one step; Discard leaves project and library unchanged and deletes the files.
- [ ] Vocals on gives singing, off gives instrumental. The model choice is remembered after a restart.
- [ ] Wrong key: "did not accept your API key" with Open Settings…; Wi-Fi off: "could not be reached"; a free-tier key: "does not include music generation"; a description naming an artist: rejected, the suggestion (if any) and "Use suggestion" fill the field. The project is unchanged in every case.
- [ ] German UI: every text in the window and in Settings is German and fits.

## Milestone v0.4 (2026-12)

### Import buttons with the real dialog (#22)

Agents cannot run this (the real dialog, and the bug only shows on Windows):
the user checks it from the pre-release, on Windows and on macOS.

- [ ] Each entry point opens the dialog in front of the app: the header
  "Import files…" and "Import folder…" buttons, the empty-state actions, and
  the app menu "Add files to library…" / "Add folder to library…".
- [ ] Picked files and a picked folder land in the folder that is open in
  the library (and show up in the grid).
- [ ] Cancel imports nothing and shows no error.
- [ ] The dialog is modal to the main window: the app does not react while it
  is open, and it cannot hide behind the main window.
- [ ] Same for every other file dialog (#22, #23; check on Windows from the
  pre-release): "Open project…" in the projects window (parented to that
  window), "Save a copy…", the export file dialog (parented to the export
  window) and "Add music…". Each opens in front of its window, the window
  is modal while it is open, and Cancel changes nothing.

### Deleting a library folder (#23)

Make a folder with a few photos and a subfolder holding more.

- Delete it via the folder menu, then again via Delete on a focused folder
  tile: the dialog names the folder and the item count of the whole subtree
  and says the files on disk are not deleted.
- Cancel and Esc keep everything.
- Delete (button or Return) removes the folder, the subfolder and all their
  photos from the library; the files on disk are still there.
- Restart the app: the photos of an imported (watched) folder that was
  deleted do not come back.
- An empty folder is deleted without a question.
- After Cancel, Esc, Delete, Return, and after an empty folder was deleted
  with the Delete key: the arrow keys move the selection in the grid at once
  (no click needed).
- Open a subfolder, delete one of its ancestors: the library shows the
  deleted folder's parent.

### Preview when jumping between photos (#24)

With 20+ freshly imported photos (empty thumbnail cache: delete the cache
folder first), on macOS and Windows:

- [ ] Clicking photos on the timeline and pressing ↑/↓ between them never
      leaves the monitor grey.
- [ ] While a photo loads, the previous picture stays on the monitor.
- [ ] The app stays responsive while the photos load.
- [ ] A photo whose file is missing shows the grey placeholder.

### Getting around a long timeline (#25)

With a real mouse on macOS and Windows, on a long show (100+ clips):

- The scrollbar below the ruler is always visible; dragging the thumb scrolls the timeline, a click on the track pages by one view.
- The thumb lights up only under the pointer (not over the bare track); pressed is brighter. Releasing a thumb drag does not page.
- One wheel notch scrolls about 15 % of the visible width (wheel detection relies on 60 px line deltas; fractional or accelerated deltas fall back to 1:1). A trackpad scrolls 1:1.
- Home / End, the Go to start / Go to end buttons next to Play and View > Go to start / Go to end move the playhead and scroll so that it is visible.
- Zoom with the slider, the View menu and Cmd/Ctrl +/- keeps the playhead where it is on screen; when it was off screen it is centred. View > Zoom to fit shows everything.
- Home / End inside the inspector's text fields and the text editor never move the playhead (Windows: they move the cursor; macOS: they do nothing, as Slint text fields do not use them).
- View > Go to start / Go to end carry no shortcut on purpose: a native Home / End key equivalent would be taken before text fields (macOS native menu and Windows).

### Crop area from the timeline and the inspector (#26, #32)

- Right-click a single photo clip: "Crop area…" opens the window. A video
  clip shows it disabled. The inspector button appears only with exactly one
  photo clip selected. A photo that is not in the library (project from
  another computer) has both entries disabled.
- After saving, the monitor, the timeline card and an export of a "Fill
  frame" clip show the new area; a "Fit inside" clip stays "Fit
  inside".
- Undo restores the old area in the library (open the photo in the
  library) and after closing and reopening the project; redo sets the new
  one again.

### Free transform (#27)

- [ ] Select one photo: Transform in the monitor bar and "Transform" in the inspector both turn the handles on and off together; with a video, a collage, a title or several clips selected the bar button is disabled.
- [ ] Turning it on while the playhead is elsewhere jumps to the middle of the clip; the picture stops moving (Ken Burns off) and comes back when you leave.
- [ ] Drag the picture, each corner (zoom), each edge (crop) and the round knob (turn): the monitor follows live, one Undo reverts the whole drag.
- [ ] Snapping: the picture centre snaps to the frame centre (guide line), its edges to the frame edges, the angle to 0/90/180 degrees; with Cmd (macOS) / Ctrl (Windows) held there is no snapping.
- [ ] Arrow keys nudge, Shift+arrows move further; each key press is one undo step.
- [ ] Handles outside the frame can be dragged: zoom a photo to 300 %, then grab a corner, an edge handle and the rotate knob where they lie outside the frame (in the margin and near the panel edge); the monitor does not zoom by itself.
- [ ] Esc and Return leave transform mode, as do Play, selecting another clip and opening another project; a click beside the picture does nothing.
- [ ] One undo step each for a drag, a nudge, a typed inspector value and Reset.
- [ ] The monitor, the timeline card and an exported file show the same picture (Contain and Cover, with Rotate 90 degrees, with Ken Burns).
- [ ] Another clip of the same photo keeps its own framing; Duplicate keeps the transform of the copy.
- [ ] Videos, collages and titles offer no Transform.
- [ ] Portrait project (9:16): the round knob above the frame can still be grabbed.

### Collage framing (#34)

- [ ] Rotate a photo clip 90 degrees and give it a zoom or offset (Transform), then "Make collage" with another clip: the cell shows the picture turned and framed like the clip did, in a portrait-shaped cell; a turned video carries its turn too.
- [ ] "Split into clips" gives each clip its turn and transform back; one Undo each restores the previous state exactly.
- [ ] Cell menu (timeline submenu and inspector) "Rotate left / Rotate right" turns only that cell: the same picture in the library, in another clip and in another collage stays as it was; one Undo per click.
- [ ] Swapping two cells moves each picture with its turn and transform; removing a cell drops its framing; a picture dropped into a collage starts unturned.
- [ ] The timeline card and the inspector canvas show the cells turned and transformed like the monitor.
- [ ] Cell menu "Transform" (timeline submenu and inspector picture menu) turns the handles on for that cell: a 1 px accent outline marks the cell, the handles sit on the cell's picture; it is disabled for a video cell.
- [ ] Cell transform: drag, corner zoom, edge crop, rotate knob, arrows, snapping (cell centre and edges), Reset and Esc/Return work like on a clip; the monitor, timeline card and an export show the same cell; one Undo per drag.
- [ ] The picture is clipped to its cell in the monitor and export; the overlay itself is not clipped (handles outside the cell can be grabbed).
- [ ] Double-click a single photo clip's picture in the monitor: Transform turns on; double-click a photo cell of a collage: that cell's transform; double-click a text still edits the text; a video does nothing.
- [ ] Carry in and out: Make collage keeps each clip's turn and transform; Split gives them back.
- [ ] Open a project saved before v0.5: collages look as before (cells unturned, no transform).

### Library sharpness (#30)

- [ ] Import photos with a few blurry ones; after a moment photo tiles show a green, yellow or red badge bottom-right; hover shows "Too blurry – sharpness 18" style text. Videos and audio show none.
- [ ] Sort by "Sharpness": blurriest first, unchecked photos last; the arrow reverses it.
- [ ] List view (wide panel): a "Sharpness" column with badge and number; clicking its header sorts; narrowing the panel drops it first.
- [ ] Toggle "Blurry only" (blur icon): only yellow and red photos remain; the clear-filters action switches it off.

### Monitor zoom (#33)

- [ ] The top toolbar's right end shows a zoom slider, a percent readout ("100 %") and "Fit" (disabled at 100 %).
- [ ] Drag the slider to 25 %: the picture and any texts shrink together around the centre; the readout follows.
- [ ] Alt/Option + wheel or trackpad over the monitor zooms out and in (10-100 %); a plain wheel does nothing.
- [ ] Select a photo, Transform, zoom it to 300 %, set the monitor to 25 %: every corner, edge handle and the rotate knob is visible and can be dragged; the hit areas stay as large on screen as at 100 %.
- [ ] Entering and leaving Transform, dragging, playing and opening another project never change the zoom; "Fit" returns to 100 %; a restarted app starts at Fit.

### Timeline sharpness (#30)

- [ ] Put a sharp photo, a blurry one and a small (about 300 px) photo on the timeline: a moment later the cards show a green, yellow or red badge at the top left (after the Ken Burns badge); the small photo is red because it is enlarged to the frame; hover shows "Too blurry – sharpness 18" style text. Videos and colour cards show none.
- [ ] Open the crop area of a photo and pick a blurry detail: its card's badge changes colour after a moment without restarting. Zoom the clip (transform mode) far in: the badge turns yellow or red; zoom back: it returns.
- [ ] A photo with Ken Burns zoom-in is judged on the zoomed end.
- [ ] A collage card shows the worst of its photo cells; after cell framing (zoom) of one cell the badge may change; a video cell is ignored.
- [ ] While scoring runs the cards simply show no badge (no spinner, no flicker); the editor stays responsive with hundreds of photos.
- [ ] The badges judge against the project's reference size (1080p until an export remembers another resolution).

### Remove objects (#28)

- [ ] Right-click one photo in the library: "Remove objects…" opens the window; with a video, two items or an undownloaded photo selected it is disabled. The app's Library menu has the same two items.
- [ ] Brush over an object, "Remove", look at the preview, "Keep", close the window: the library cell shows a sparkle badge (top right, not over the sharpness badge) and the thumbnail is cleaned. The same photo is cleaned on the timeline, in the monitor preview and in an export, also in a second project that uses it.
- [ ] Ctrl+Z (or Edit > Undo) brings the original back everywhere; Redo cleans it again.
- [ ] "Restore original" (context menu, Library menu, inspector button) brings the original back for all selected cleaned photos in one undo step; the badge goes away, undo restores the cleaned file.
- [ ] Library inspector of one photo: "Objects removed: No / Yes", the brush button opens the window, "Restore original" shows only when cleaned.
- [ ] Select one photo clip on the timeline: "Remove objects…" next to "Crop area…" in Framing, and in the clip's context menu. Two clips, a video or a collage: no button.
- [ ] Cancel while a removal runs: nothing is written. An unreadable photo shows the message and stays editable.
- [ ] Turn Wi-Fi off on a fresh install (no downloads yet): removal works, no network access is attempted.

### Export warning for blurry photos (#30)

- [ ] Put a small (about 300 px) photo on the timeline and click "Export…" in the export window: "Some photos look blurry" opens inside the window, listing the photo with a red badge, its name and "sharpness N". Nothing is asked for yet.
- [ ] "Cancel" or Esc closes the question; the export window stays open and nothing is exported. Return picks "Export anyway" and opens the file dialog.
- [ ] Click a listed photo: the question and the export window close, and that clip is the only selected clip on the timeline and scrolled into view. No file dialog appears.
- [ ] With only sharp photos (or videos and colour cards) "Export…" goes straight to the file dialog, as before.
- [ ] Choose 4K, click "Export…": photos that were green at 1080p may now be listed; the project then judges its timeline badges at 4K (after saving and reopening too).
- [ ] With hundreds of fresh photos "Export…" shows "Checking sharpness…" with a disabled button until all are scored, then continues; changing an option or closing the window during that cancels the wait.

### v0.7 fixes

- [ ] Two songs with a gap, Fade in and Fade out at 3 s: both songs fade at both ends in the preview and in the export; overlapping songs crossfade instead. Changing a fade during playback is heard at once.
- [ ] Export a long photo with three texts one after another: all three are in the video, animations included.
- [ ] Drag the playhead on the ruler near a clip edge: it sticks to the edge; with Cmd/Ctrl held or snapping off it does not.
- [ ] Alt+Cmd/Ctrl+C on a text, select others, Alt+Cmd/Ctrl+V: they take its look (macOS and Windows), one undo.

### Several audio tracks (#31)

- [ ] A real iPhone or camera .mov with several audio tracks (take one with sound, ideally with a spatial or second audio track): the sound is audible in the preview, and in the exported video. A file with an unplayable track plays silent on that track and logs a warning once.

### Moved and missing files (#43)

- [ ] Put a song and a photo from a folder that is not watched on the timeline, close the app, move both files to another folder. Open the app: the song block shows the warning icon and outline, the photo card a warning badge and a faded picture; hovering either says "File missing: <old path>". The Music inspector row says the same; selecting the photo shows "File missing" with the path in the clip inspector.
- [ ] Import the two files from the new folder: the library says they were already in the library, the marks go away within a moment, Play plays the song. Edit > Undo is not offered for this and the project shows no unsaved changes.
- [ ] Open another project that uses the same song: it plays without a re-import.
- [ ] Move a file inside a watched folder: after the rescan the open project follows it without any mark.

### Exact durations, song edges, text beside a clip (v0.7.0)

- [ ] Photo, transition, text, animation and music fade durations are typed numbers with step buttons; "3,25" and "3.25" both work.
- [ ] Type a duration, then click another clip without Enter: the first clip gets the time, the second keeps its own.
- [ ] Two overlapping songs: the end of the first and the start of the second can both be dragged, whichever song is selected.
- [ ] Right-click the text track just past the last clip > Add text here: the text spans that clip; far past it, it starts at the end of the show.
