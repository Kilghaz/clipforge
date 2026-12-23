# Architecture (living document)

Redrawn from the code after each milestone. Last update: crop areas replace focus points (v0.5, ADR-0022).

## Crates

| Crate | Purpose | Key types today |
|---|---|---|
| `clipforge-core` | Model, commands, undo, time | `Project`, `Clip` (photo / video / colour card / collage), `Collage` (`CollageLayout`, `CollageSpacing`, `CellFraming`, `arrange`), `CropArea` (`crop_window`), `TextItem` (text track), `text_preset` (gallery blocks), `TransitionKind`, `Motion`, `Music` (`Song` with start and trim, `song_spans`, `MusicEnvelope`, `move_songs` / `trim_song` / `split_songs` / `add_songs`), `Command`, `History` (with merge groups), `shuffle`, `timeline::{placements, frame_at, opening_overlap, entry_overlap}`, `Ticks`, `FrameRate` |
| `clipforge-media` | Probing, stills, streaming decode | `MediaInfo`, `Prober`, `StillDecoder`, `ImageBackend`, `FfmpegCli` (+`frame_at`), `VideoReader`, `AudioReader`, `Backends` |
| `clipforge-library` | Catalogue, cache, import jobs | `Catalogue`, `Query`, `MediaRecord`, `ThumbCache`, `Library`, `LibraryEvent` |
| `clipforge-render` | GPU compositor (wgpu) with CPU fallback (ADR-0010), caption text | `FrameRenderer` (`render`, `render_hlg`), `best_renderer`, `GpuCompositor`, `colour` (transfer functions, tone map), `Frame16`, `Compositor`, `text::TextRenderer`, `text_motion::{text_draw, TextDraw}`, `draw::draw`, `transition::apply`, `Frame`, `SourceProvider`, `layout::{place, picture_rect, cell_rect}`, `RenderQuality` |
| `clipforge-export` | Planner, frames, audio mix, ffmpeg sidecar | `ExportOptions` (+`Advanced`), `EncodePlan`, `Exporter`, `TimelineFrames` (SDR / HDR), `FileSources`, `sdr_frame`, `verify`, `audio::{Mixer, mix, write_mix}`, `EncoderCatalog`, `Yuv420` |
| `clipforge-jobs` | Background work | `Scheduler`, `Priority`, `CancellationToken`, `Progress`, `JobEvent` |
| `clipforge-platform` | OS glue | `AppDirs`, `cloud_status`, `icloud_stub`, `hydrate`, `hevc_playback`, `open_uri`, `reveal_in_file_manager`, `keychain` (`SecretStore`, `OsKeychain`, `MemoryStore`; ADR-0019) |
| `clipforge-i18n` | Languages | `Language`, `LanguagePreference` |
| `clipforge-online` | Network services (ADR-0019): ElevenLabs Music with the user's own key | `Client` (`compose`), `Transport` / `HttpTransport` (blocking ureq + rustls), `MusicError`, `Model`, `track_lengths`, `generate` (job body: tracks in order, cancel + cleanup) |
| `clipforge-retouch` | Object removal (ADR-0024): padded crop around the mask, model at its own size, feathered blend only inside the mask, so unmasked pixels stay bit-identical. IO-light: only lossless PNG writing | `remove`, `Inpainter`, `Picture`, `Mask`, `RetouchError`, `write_png`, `model_path`, `load_model`, `testing::FlatInpainter` |
| `clipforge-app` | Slint UI | `MainWindow` (library panel + editor), tool windows (`SettingsWindow`, `ExportWindow`, `GenerateMusicWindow`, `ProjectSettingsWindow`, `ProjectsWindow`, `CropAreaWindow`, `AboutWindow`), `LibraryState`/`EditorState`/`Shell` (Slint globals), `LibraryController`, `EditorController`, `Player` (frame fetchers + cpal audio), `editor_view`/`library_view`/`generate_view` (pure), `SettingsStore` |
| `xtask` | Dev tasks | `check-deps`, `fixtures`, `icons` |

### App layout

The two controllers are split by area; every part is an `impl Inner` on
the same state, the pure view models next to them are tested without a
window.

| Controller | Parts |
|---|---|
| `editor_ui` | the controller, commands and sync; `gestures` (trim, transition drag, clip press / drag), `texts`, `gallery` (text block gallery: tile pictures, add, drag, apply), `music_titles`, `songs` (select, move, trim, split songs on the music lane), `collage`, `files` (projects, autosave, project settings window), `export` (export window and job), `generate` (Generate music window, ElevenLabs job, preview, Add / Discard) |
| `editor_view` | timeline geometry, selection, media references; `collage` (make, fill, split, cell geometry) |
| `library_ui` | the controller, grid sync and library events; `selection` (keyboard, marquee, drag and drop), `organise` (folders, tags, fixes), `crop` (crop area window) |
| `library_view` | grid geometry, navigation, crop area geometry |
| `song_view` | music lane blocks and crossfade marks, song drag / trim with snapping, split targets (#37) |
| `text_gallery` | pure gallery logic (block → text, drop target, restyle targets, preview loop); `tiles` (tile pictures on a worker thread) |

## Dependency graph

```
                 ┌────────── app ──────────────────┐
                 │      │      │     │     │      │
              export  library  render i18n platform online
               │  │     │  │     │                  │
             render jobs media jobs media           jobs
               │          │
             core ◄───────┘
```

`core`, `jobs`, `platform`, `i18n` have no internal dependencies; `online`
depends on `jobs` only (lengths are plain milliseconds, not `Ticks`);
`retouch` also depends on `jobs` only.

## Generated music (#18, ADR-0019)

```
"Generate music…" ──► GenerateMusicWindow (key from platform::keychain,
   plan = online::track_lengths(total_duration)) ──► Generate
   ──► job "generate-music" (Soon): online::generate
        per track: Client::compose (POST /v1/music, Transport = ureq)
        ─► stream body to <data>/generated-music/<name>.mp3 (cancel checks)
        ─► Progress; cancel / error removes the files
   ──► result: Player::play_file preview ──► Add: Library::import, wait
        until probed ─► ONE Command::SetMusic (one undo step) | Discard: delete
```

The key never leaves the keychain except into the request header; settings
remember only the model.

## Library pipeline (Milestone 1)

```
drop / picker ──► Library::import (job, Soon)
   enumerate (walkdir, no file reads) ─► prepare (fingerprint head+tail 1 MiB;
   placeholders get a provisional fingerprint) ─► Catalogue::add_many (200/tx)
   ─► LibraryEvent::ItemsAdded ─► probe jobs (Background, 25 items each)
        probe: Backends::probe ─► Catalogue::set_info / set_probe_failed
               ─► ItemUpdated ─► eager Small thumbnail into ThumbCache
UI cell shown ──► Library::request_thumb(id, level, Interactive)
   cached? path now : job (dedupe + reprioritise) ─► ThumbReady / ThumbFailed
```

Rules baked in: placeholders are never read; audio, failed probes and
thumbnails that failed this session are not retried; the cache is
content-addressed by fingerprint and trimmed to 2 GB at startup.

Measured on an M3 Max (release, `perf_import_5000_jpegs`): 5 000 files
registered in 0.44 s, probed with small thumbnails in 1.8 s, `query_ids`
over 5 000 rows in 1.1 ms.

## Editing and export (Milestone 2)

```
Slint EditorState ── callbacks ──► EditorController { Project, History, Selection }
        ▲                                 │ Command::apply → inverse pushed to History
        │ TimelineClip model, preview     ▼
        │ image (960x540 RGBA)      best_renderer().render(project, playhead, Preview,
        │                                 PreviewSources ← library 1280 px thumbs)
        │
   Export… ──► job: TimelineFrames(project, best_renderer(), FileSources(full decode))
               ──► Yuv420 per distinct picture ──► ffmpeg stdin ──► .mp4
               progress via -progress pipe, cancel kills the process
```

Rules: the project changes only through `History::apply`; bulk edits with
an empty selection apply to every clip and also become the project's
defaults for newly added clips; a photo clip outside a transition is
rendered once and its yuv buffer re-sent for every frame; autosave to
`<data>/autosave.clipforge.json` three seconds after the last change.

## Transitions and motion (Milestone 4)

```
Clip.transition_in: Transition { kind: TransitionKind (13), duration }
Clip.motion: Motion (None, ZoomIn/Out, Pan×4) — photos only
compositor: frame_at(t) ─► render_clip(current) [+ render_clip(outgoing)]
            render_clip: place(fit) ─► Motion::camera(progress) zoom/pan
                         ─► draw(src, rect)   (only the visible source part is resampled)
            transition::apply(kind, from, to, progress)  (slides/wipes/zoom eased)
            first clip: opening_overlap ─► apply(kind, solid black|white, frame)
bulk: Command::SetTransition / SetMotion (same value), SetTransitionEach /
      SetMotionEach (per clip, from shuffle::{transitions, motions}(seed))
```

Offsets: `Clip.offset` is `None` for a clip attached to the previous one
(overlapping by its transition, the default) or `Some(t)` for a clip
placed by hand relative to the previous clip's end (negative overlaps,
positive leaves a gap = black). The transition plays over the actual
overlap; without one it plays in from black (`timeline::entry_overlap`,
like the first clip). Overlaps are capped at half of either clip. Timeline
gestures (`editor_view::{trim_in_place, move_in_place, drag_transition}`)
never move other clips and apply one `UpdateClips`; "Remove gaps"
(`SetOffsets` with `None`) re-attaches.
Texts sit in fixed lanes (`TextItem.lane`, `text::{lane_free,
paint_order}`); upper lanes are drawn on top.

Rules: overlaps are capped at half of either neighbour (the inspector says
"Shortened where clips are too short"); a shuffle never gives two
neighbouring clips the same kind; export re-renders every frame of moving
photos and of the opening, and reuses the frame of still photos.

## Library organisation (ADR-0013)

The catalogue holds virtual folders (`lib_folder`, one folder per item),
tags (`tag` / `media_tag`), the user's fixes (`captured_override_ms`,
`rotation_override`) and the imported folders (`watched_root`). Nothing is
written to the files. `Library::import_into` puts new items into a folder
and remembers the folder on disk; `rescan_watched` (startup) and `watch`
(`notify`, debounced) add new files, mark vanished ones `missing` and
relink moved ones by fingerprint. Fixes reach projects through `MediaRef`
(`captured_at_ms`, `rotate`) via `Command::UpdateMedia`; the compositor
draws `Project::clip_rotation` (clip + media fix). The library panel shows
one folder at a time (`library_view::crumbs`, `FolderScope::In`); any
search or filter lists the folder's whole subtree (`FolderScope::Within`).

## Projects (ADR-0014)

Projects live in `<data>/projects/<uuid>.clipforge.json` and are saved by
the autosave (`EditorController` → `ProjectStore::save`, which stamps
`created_at_ms` / `modified_at_ms`). Metadata (`Project::name` as the title,
`event_date_ms`) changes through `Command::SetProjectInfo`. The project
browser (`projects_ui`) lists `ProjectStore::list` summaries cached in
`projects/index.json` by file mtime. `projects::startup` decides between
reopening the session's project and showing the browser.

## Collages and crop areas (ADR-0022, ADR-0023)

```
ClipSource::Collage { duration, collage: Collage { layout, slots, background, spacing } }
   Clip::media_ids / uses          every media a clip shows (prune, used badge, HDR, export)
   Project::collage_limit          shortest video = longest duration (validate, commands, trim)
   Command::SetCollage             layout / cell order / spacing / background / cell framing, one undo step
   Collage.framing                 per-cell turn + transform, parallel to slots (ADR-0023); edited by
                                   cell transform mode (TransformTarget::Cell; menu "Transform" or double-click)
   make / split (app editor_view)  Batch[RemoveClips, InsertClips]; Collage::arrange picks
                                   the layout and order that crop least
render: Collage::rects(w, h) ─► per cell: source (photo or video frame at local time,
        from 0) turned by the media fix ─► layout::frame_placement(crop area) ─► draw_in / scissored quad
        on the collage background; frames with a video cell are never reused in export
MediaRef.crop ◄─ library media.crop_* (schema v4) via the fix hook (UpdateMedia)
   crop::crop_window: the smallest cell-shaped window that contains the crop area, centred on
   it, slid inside the picture (background beside the picture if it is larger); also "Fill frame"
app: CollageLayoutPicker, CollageSlots (inspector, library drop target via
     EditorState.collage-drop-rect), CropAreaWindow (library; kept above the main window)
0–6 pictures (ADR-0016): Add collage = empty collage; add / remove keep the order and
     re-pick the layout (Collage::best_layout); layouts One and Empty
```

The picture menu of a cell (inspector and timeline submenu) is bridged:
the editor finds the cell and calls the hook that
`LibraryController::picture_menu_handle` returns, which prepares the
library's crop area, rotate, tag and reveal items for that one picture.

A project that is opened (or resumed) takes the library's current fixes
of its media (`editor_view::adopt_library_fixes`: the file's current path,
capture date, rotation, crop area), so a crop area set while another project
was open applies everywhere. Paths also follow while a project is open
(#43, ADR-0026): the library's `ItemUpdated` (a relink by import or rescan) reaches
`editor_ui::missing`, which sets the record's path on the project's
reference directly (no command: no undo step, no unsaved changes) and again
after undo or redo. A background job (`missing-files`) stats the project's
files on open, on every path change and on library updates; songs and clips
whose file is missing show a warning on the timeline and in the inspector. Videos in a collage are silent: the audio mixer only mixes
`ClipSource::Video`. Export keeps `sources::reader_limit` readers and
stills (the two busiest neighbouring clips).

## Free transform (ADR-0021)

A photo clip carries `Clip.transform` (`core::transform::Transform`): zoom,
offset, any-angle turn and a per-edge `Crop`, all integers, omitted from the
file when it is the identity. `Command::SetTransform` sets one value per clip
(drag, nudge, typed value or Reset of several clips = one undo step);
`Project::validate` rejects transforms on non-photos.

The geometry lives once in `clipforge_core::transform`: `Transform::place`
turns the fit rectangle into a `Placement` (visible part, `src` fractions,
rotation) and `with_camera` puts the Ken Burns camera on top. The CPU
compositor (`render::draw::draw_placed`), the GPU compositor (quad with uv and
rotation), the timeline card and the monitor overlay all use it. Clips without
a transform keep the old rectangle path unchanged. A transformed clip skips
the Fill-frame crop-area clamp, so black may show.

Monitor transform mode: the maths is the view model
`editor_view::transform_edit` (unit-tested without a window), the wiring is
`editor_ui/transform.rs`, the overlay is `ui/transform_overlay.slint`. The
monitor edits without Ken Burns.

## Texts follow clips (ADR-0017)

Each text carries an optional `TextAnchor` (clip and offset from the
clip's origin). `Command::apply` moves anchored texts after every step and
records their old state in the inverse; `InsertTexts`/`SetTexts` anchor
new or moved texts to the clip under most of their span.

Text lanes stay compact (no empty lanes): every text command is followed,
in the same undo step, by `compact_lanes`; projects compact on load.

## Inspector and tool windows (audit 2026-09)

The inspector acts on the selection only: with nothing selected it shows
an empty state and changes nothing. Tool windows (export, project settings,
crop area) stay above the main window (`window_chrome::keep_above_main`),
close on Esc / Cmd/Ctrl+W after applying what was typed, and are released
when they close. Quitting with a running export asks first.

## Data at rest

- Settings: `<config>/settings.json` (atomic write).
- Library: `<data>/library.sqlite` (WAL, FTS5 trigram index on names; schema v3 adds focus points, v4 turns them into crop areas).
- Cache: `<cache>/thumbs/<hh>/<fingerprint>/{256,640,1280}.jpg`; proxies from M3.
- Project: single JSON file (`*.clipforge.json`) chosen by the user; unused media refs are pruned on save.
- Autosave: `<data>/autosave.clipforge.json`, restored on start.
- Cleaned photos (#28, ADR-0024): `<data>/cleaned/*.png`, written by the "Remove objects" window; `media.cleaned_path` in the catalogue points at the file and `MediaRecord::picture_path` prefers it, so thumbnails, preview and export show the cleaned copy while the original stays untouched. A start-up sweep (`sweep.rs`) deletes files in that folder that no catalogue row, no project (open or recent) and not the autosave refers to.

### Object removal (#28, ADR-0024)

The `clipforge-retouch` crate runs the local inpainting model. The app side (`library_ui/retouch.rs`, `retouch_run.rs`, `retouch_view.rs`) is the "Remove objects" window: brush strokes become a mask, a removal job (cancellable, off the UI thread) produces a preview, "Keep" chains passes, closing writes one PNG to `<data>/cleaned` and calls `Library::set_cleaned`. The write goes through the library fix hook, so the project gets one `UpdateMedia` command (one undo step; the editor writes undo and redo back to the library, `editor_ui/library_sync.rs`). Entry points: library context menu, app Library menu, library inspector, timeline Framing section and clip menu (photo clips). "Restore original" is `set_cleaned(ids, None)` through the same hook for all selected photos.

### Sharpness (#30)

Every photo gets a 0-100 score (`media.sharpness`, v4 column; `NULL` = not scored). The library scores photos in an Idle job (`library/src/sharpness.rs`, decoded at a fixed analysis edge, scoring in `media/src/sharpness.rs`). `set_cleaned` resets the score, and a score is only written while it is still `NULL` and the picture path is unchanged. The grid shows a badge, column, sort and filter. On the timeline, `editor_view/sharpness.rs` works out which part of each picture shows at the output size (`frame_placement`, `visible_in`, crop, turn, cell transform), and `editor_ui/sharpness.rs` scores those parts in jobs keyed by `PartKey` (media, hash of `picture_path()`, turn, source part, output size), so a late result of an old picture lands under a dead key. The reference output size is `Project::reference_frame()`, from `Project.export_resolution` (saved in the project, Full HD by default). Before an export starts, `editor_ui/export.rs` asks `export_view::blurry_clips` for the yellow and red clips and shows them in a confirm step; it never blocks the export.

### Monitor zoom (#33)

`editor_view/monitor.rs` holds the pure zoom rules (10-100 % of Fit, Alt/Option + wheel, readout). The value lives in `EditorState.monitor-zoom` and is not saved. The transform overlay fills the panel, so frame handles can be grabbed outside the picture.

### Progress of nested library calls

`JobContext::with_progress_tap` returns the same context (id, token, events) that also hands each `Progress` report to a callback. The removal job uses it to forward the steps of the inpainting call, which only knows `JobContext`, to the retouch window.

## GPU compositor (ADR-0010)

```
best_renderer() ─► GpuCompositor (wgpu: Metal / DX12 / Vulkan)
                   └─ no adapter or CLIPFORGE_RENDERER=cpu ─► Compositor (CPU)
GpuCompositor::render: clip ─► quad into target A (fit, rotation, camera)
                       outgoing clip or opening colour ─► target B
                       transition pass (alpha / offset / scissor / solid) ─► out
                       ─► read back RGBA ─► Frame (same as the CPU path)
caches: stills with mips (LRU, 768 MB), one texture per video (re-upload on new frame)
```

`tests/gpu_matches_cpu.rs` keeps both compositors in step; it skips when
no adapter is available.

### Preview stills (#24)

Preview pictures of photos are decoded by `"preview still"` jobs
(`PreviewStills`, a byte-bounded LRU), never on the UI thread. The preview
worker returns each `RenderedFrame` with the ids its own render missed. The
editor requests those thumbnails and decodes them by job; while a missing
photo is still loading the monitor keeps the frame it shows, and when it is
loaded the preview renders again. Only photos that cannot be loaded (failed
or unavailable thumbnail) show the grey placeholder.

## Music and titles (Milestone 5)

```
Project.music: Music { songs: [Song { id, media, start, source_in, source_out }], volume, fade_in, fade_out, looped, duck }
   music::song_spans(project, show_end)  songs where they sit (ADR-0025): gaps silent, equal-power
                                         crossfades per overlap (at most two at once), the whole
                                         arrangement looped from the last song's end, cut at the end
   music::MusicEnvelope                  volume × ducking under video sound; each song's own fades and crossfades are SongSpan::level_at (ADR-0027)
   music::{move_songs, trim_song, split_songs, add_songs}  pure edits within the rules → SetMusic
export::audio::Mixer(project, sources, from)
   voices = video clips (transition cross-fades) + song spans (envelope × own fades and crossfades), opened lazily
   ├─ export: write_mix → WAV (streamed, cancellable) → ffmpeg
   └─ preview: player feed thread → cpal ring buffer
ClipSource::Title { duration, background }   colour card on the video track
Project.texts: [TextItem { text, start, duration, x, y, width, style, enter, exit }]
render::text::TextRenderer (parley + swash, six bundled OFL fonts, no system fonts)
   text block image cached by (text, style, box width, frame size); position applied at draw
   text_motion::text_draw(item, t) → TextDraw (ADR-0020): pieces of the block image
      (src rect, dst rect, rotation, alpha, clip), optional TextEffect (blur, glitch:
      CPU image, cached per renderer via TextRenderer::resolve), optional box fill
      whole-block motions: one piece; letter / word / line motions: the image cut into
      line bands split at letters (TextImage.lines), staggered over the animation
   both compositors draw the text track over the finished frame (after transitions)
app: TextLane (time), TextOverlay (WYSIWYG on the preview), text_view (pure gestures)
core::text_preset::presets() → TextPreset (gallery block: look, place, motion, length; no IO)
   preset.text(wording, start) → independent TextItem; preset.apply_to(item) keeps wording and timing
app: TextGalleryPage (Texts tab), text_gallery (pure), editor_ui::gallery (InsertTexts / SetTexts)
```

Commands: `SetMusic` (songs and settings in one), `InsertTexts`,
`RemoveTexts`, `SetTexts` (move, resize, restyle, retime any number of texts
in one step), `SetTitleBackground`; colour cards are clips inserted with
`InsertClips` and count as stills for `SetPhotoDuration`. Typing a text uses
`History::apply_merging`, so a typing session is one undo step. Projects
saved with the earlier per-clip captions are converted to texts on load.

## HDR and export (Milestone 6, ADR-0011)

```
HLG/PQ video ─► VideoReader (rgb48le, BT.2020, own transfer) ─► VideoFrame::Hdr
   SDR output: export::sdr_frame ─► colour tone map (bands, all cores) ─► 8-bit texture
   HDR output: hlg_source ─► Rgba16 texture (HLG kept; PQ converted)
SDR photos / text / colour cards ─► shader flag: sRGB → HLG at 203 cd/m² (HDR only)
GpuCompositor::render_hlg ─► Frame16 ─► Yuv420::from_frame16 (10-bit BT.2020 NCL)
   ─► ffmpeg HEVC Main10, arib-std-b67 ─► verify (ffprobe vs plan)
```

- `MediaRef.hdr` is set from the library's probe; `Project::has_hdr_sources`
  gates the dialog's HDR switch, together with the preview worker's
  `supports_hlg` (a GPU renderer exists).
- `ExportOptions` = resolution, quality, HDR, YouTube, `Advanced` (codec,
  frame rate, video / audio bitrate, container; `None` = automatic).
  `EncodePlan::build` resolves conflicts: HDR is always HEVC, YouTube is
  always MP4 with closed 2 s GOPs and AAC 384 kbit/s.
- After encoding, `export::verify` probes the file and compares codec, size,
  duration, colour tags and audio with the plan; differences are shown as a
  warning, the file is kept.
- The app copies the project at export start. Export has its own
  non-modal window (`ExportWindow`, state in the `ExportState` global, as
  Slint globals are per window); closing it never cancels, and a toolbar
  status button in the main window shows progress and the result. Time left is approximate (`export_view::minutes_left`).

## Windows parity (Milestone 7, ADR-0012)

- **Encoders:** `EncoderCatalog::pick_verified` walks the preference list;
  a listed hardware encoder (VideoToolbox, NVENC, QSV, AMF, Media
  Foundation) is used only after `args::probe` (three frames into the null
  muxer with the real options) succeeds; results are cached per process,
  binary and pixel format. GPU encoders get NV12 / P010.
- **Cloud files:** `Library::download` → `platform::hydrate` (read-through
  for Cloud Files / File Provider, `brctl download` for iCloud stubs) →
  real fingerprint, `CloudState::Local`, probe, thumbnail. Events
  `DownloadProgress` / `DownloadFinished` drive the library status bar.
- **Installer:** `cargo xtask ffmpeg-bundle` → `target/ffmpeg-bundle/` →
  cargo-packager resource `ffmpeg\` next to `clipforge.exe`; CI installs
  the NSIS package silently and runs the bundled `ffprobe`.
- **Audio tracks:** preview and export mix every decodable audio track of a
  video (`AudioReader`, `amix=normalize=0`); ffmpeg ≥ 4.4 required (amix normalize=0).
- **Look:** `build.rs` honours `CLIPFORGE_SLINT_STYLE` so the Fluent style
  can be rendered on a Mac; `window_chrome::dark_title_bar` asks winit for a
  dark title bar on both windows.
- **No console (#8):** release builds are GUI-subsystem programs;
  `platform::attach_parent_console` attaches to the starting shell's console
  so logs still show there. Every ffmpeg/ffprobe spawn goes through
  `clipforge_media::quiet_command` (`CREATE_NO_WINDOW`), guarded by the scan
  test `crates/media/tests/spawn_scan.rs`.

## Hardening (Milestone 8)

- **Session:** `app::session` owns the autosave envelope (`Session`:
  project, its file, unsaved flag, time; legacy bare projects still load),
  the `session.running` marker (left behind = the last session crashed) and
  the panic hook that writes `crash-<ms>.log`. Every start resumes the last
  session; after a crash the editor shows an `InfoBar`.
- **Watchdog:** `media::process::Process` runs every streaming ffmpeg
  (video and audio) with a watchdog thread: a read that waits longer than
  60 s (first data) or 15 s (later) kills the process and fails with
  `MediaError::ToolStalled`; a non-zero exit at end of output is
  `ToolFailed`, not the end of the video. The preview (`Player`) and the
  export (`FileSources`) give a video up after three failures in a row: it
  shows black / the placeholder, the status line or the export result
  names it.
- **Memory ceilings:** preview stills (`ByteLru`, 512 MB), timeline
  thumbnails (96 MB), GPU still textures (768 MB, since ADR-0010) and GPU
  video textures (512 MB, `GpuCompositor::set_video_budget`) are
  least-recently-used caches with byte budgets; the export keeps at most
  `MAX_READERS` (4) ffmpeg readers open; preview fetchers close after 4 s
  idle; the library grid only holds images of visible rows; the disk
  thumbnail cache has its own cap.
- **Fuzzing:** proptest-based fuzz tests on stable Rust, run in CI with a
  few hundred cases and locally with `PROPTEST_CASES`: project files
  (random, truncated, mutated; whatever loads must validate and survive the
  timeline maths), ffprobe output, EXIF, ffmpeg progress and encoder
  listings, the autosave. Findings so far: unbounded times (now limited to
  `Ticks::MAX_SPAN`, 24 h, and checked sums), a zero frame-rate
  denominator (rejected at deserialisation), negative ffprobe durations.
- **Damaged library:** `Library::open_recovering` moves a catalogue that
  cannot be read aside and starts fresh (never one from a newer version);
  the library panel says so.

## Releases (ADR-0018)

- **Trigger:** every push to `main` with a green `check`. The `release-plan`
  job runs `cargo xtask release-plan`, which reads the conventional commits
  since the last `v*` tag. Only `feat`, `fix` and breaking commits release;
  pull requests and docs-only pushes never do.
- **Versioning:** the git tag is the version. `package` runs
  `cargo xtask set-version` so the build carries it; nothing is committed.
  The first tag takes the version in the root `Cargo.toml`. Below 1.0 every
  release is marked as a GitHub pre-release.
- **Assets:** macOS `.dmg` (Apple Silicon, unsigned), Windows NSIS `.exe`,
  `THIRD_PARTY_LICENSES.html`, `SHA256SUMS.txt`. The notes end with the
  bundled ffmpeg version and a link to its source (GPL).
- **Races:** `publish` is never cancelled and refuses to tag when another
  release landed meanwhile.
- **Where:** `.github/workflows/ci.yml`, `xtask/src/release_plan.rs`,
  `xtask/tests/workflow.rs`.
