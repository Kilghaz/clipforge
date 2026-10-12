# Generate music with ElevenLabs (#18) — behaviour decisions

The user wants music that fits the mood and length of the slideshow
without hunting for a song: describe it, listen, add it, using their own
ElevenLabs API key (ADR-0019).

References read: DESIGN.md §1 "Long-running work, progress", "Errors,
confirmations", "Dialogs"; NN/G "Modal and nonmodal dialogs" (non-modal
windows for work next to the main task), NN/G "Progress indicators" (percent
done, let users stop), NN/G "Error-message guidelines" (what happened, how
to fix it, keep the input), Fluent "Dialogs" (default button, Esc), Fluent
"InfoBar" (app-state message with one action), Primer "Content" (sentence
case, verbs on buttons, ellipsis for actions that open a window).

## Entry points

| Where | Decision |
|---|---|
| Music lane, empty | "Generate music…" next to "Add music…" (`ActionButton`, music-note icon). Below 520 px of timeline the drop hint goes, below 400 px the button becomes an `IconButton` with the same tooltip. |
| Music inspector, Songs | "Generate music…" under "Add music…" |
| Edit menu | "Generate music…" under "Add music…" |

All three open (or bring back) the one "Generate music" window. No
shortcut: the action is rare and the menu makes it reachable by keyboard.

## The window

A separate non-modal tool window like Export (`GenerateMusicWindow`), owned
by the main window (DESIGN §3 tool window rule): the user keeps editing
while ElevenLabs composes, which takes minutes.

| Element | Component | Decision |
|---|---|---|
| No key | `InfoBar` (warning, stacked, not closable) | "API key needed" + "Open Settings…"; the form stays usable so a typed description is kept; Generate is disabled. Opening the window, or saving the key in Settings, re-reads the key. |
| Description | std `LineEdit` | one line (Enter generates); placeholder with an example, caption "Mood, genre, instruments and tempo work best." |
| Vocals | std `Switch`, off | off = instrumental (`force_instrumental`); the caption says which. No lyrics input (out of scope). |
| Model | std `ComboBox` | Music v2.5 (newest, default) / v2 / v1; the last choice is remembered in the app settings. |
| Plan line | music-note icon + text | before anything is sent: "One track of 2:30 for your slideshow." or "3 tracks of about 4:00 each, 12:00 in total: one track can be at most 5 minutes long."; empty show: "Add photos or videos first…" and Generate disabled. Follows edits while the window is open. |
| Privacy and rights | info icon + caption + `ActionButton` | the description goes to ElevenLabs and uses the user's credits; usage rights depend on their plan; "ElevenLabs music terms" opens https://elevenlabs.io/music-terms. |
| Progress | std `ProgressIndicator` + text | "Generating track 2 of 3… 42 %", caption "This can take a few minutes. You can keep editing and close this window." |
| Result | `PreviewTrackRow` per track | play / stop each track (one plays at a time, the timeline stops); "Listen first, then add…". |
| Error | error icon + text | one message per cause (key, network, credits, plan, busy, rejected description, request, disk, service); "Your slideshow was not changed."; a rejected description shows ElevenLabs' suggestion with "Use suggestion"; a bad key offers "Open Settings…". |

Buttons (`DialogButtons`, platform order): describe / failed: Generate
(default) + Close; running: Close (default, keeps going) + Cancel
generation; result: Add to slideshow (default) + Discard; adding: Close.

## Behaviour

- Generate runs as a job (`Priority::Soon`); each track's request runs on a
  detached helper thread, so cancel (and quitting) answers at once; the
  helper finishes on its own and deletes what it wrote. Cancelling does not
  refund the track ElevenLabs is composing; a caption next to "Cancel
  generation" says so.
- The API key is only ever read or written on job threads (a keychain
  prompt must not freeze the UI); the window learns "key stored or not"
  from a one-shot job when it opens or Settings change the key.
- Add with tracks the library cannot read: the readable ones are added
  (one command), the others are removed from the library and deleted; if
  none is readable the window shows an error and nothing is added.
- On start-up an idle job deletes files in `generated-music` the library
  does not know (a crash mid-run).
- Closing the window (Esc, Cmd/Ctrl+W, title bar, Close) never cancels and
  never discards; reopening shows the same state. Finishing while closed
  puts "Your generated music is ready…" (or the failure) in the status line.
- Add imports the files into the library, waits until all are read, then
  appends them to the music in one `SetMusic` command: one undo step. The
  window closes and the status line says "Added 3 songs to the music".
- Discard deletes the files; the project and the library are unchanged.
- Quitting stops a running generation and deletes a result nobody added.
- Settings > Music generation: password field + "Save key" (Enter saves);
  with a key: "API key ••••abcd", "Change", "Remove" (no confirmation: the
  key can be pasted again from the ElevenLabs dashboard, linked below).
  The key lives in the OS keychain only.
