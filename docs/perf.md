# Performance review (M8)

Measured 2026-09-29 on an Apple M3 Max (16 cores, 48 GB), macOS 26.3,
release builds. Every number comes from a test that can be rerun; the
budgets are PLAN.md §3.4.

## Budgets

| Budget | Measured | Test |
|---|---|---|
| Drop 5 000 files: rows visible < 1 s | registered in 0.44 s | `library::tests::perf_import_5000_jpegs` |
| Probe 5 000 JPEGs < 60 s | probed with small thumbnails in 1.6 s | same |
| Grid scroll at 60 fps with 20 000 rows (< 16.7 ms/frame) | 1.5 ms median, 3.8 ms p95 per frame (CPU renderer) | `app/tests/ui/perf.rs` |
| Timeline with 1 000 clips: bulk command applied and UI updated < 50 ms | command ≤ 0.3 ms; all 1 000 rows changed + redraw 21.5 ms worst (CPU renderer) | `core/tests/perf.rs`, `app/tests/ui/perf.rs` |
| Project save < 50 ms for 1 000 clips | 0.76 ms (840 KiB file); open + validate 2.2 ms | `core/tests/perf.rs` |

The UI numbers use Slint's software renderer (the screenshot tool's), an
upper bound for the app's GPU renderer. That renderer keeps coordinates in
16 bits, so the 1 000-clip test runs zoomed out (30 px per clip); the app's
femtovg renderer has no such limit.

## Rendering and export

| What | Measured | Test |
|---|---|---|
| GPU preview frame, dissolve + 2 × Ken Burns | 0.88 ms | `render/tests/perf.rs` |
| GPU 4K export frame, same | 3.5 ms | same |
| CPU (fallback) preview frame, same | 3.8 ms | same |
| CPU (fallback) 4K export frame, same | 79 ms | same |
| HLG → SDR tone map, 4K, all cores | 27 ms (single core 257 ms) | `export::sources::tests::parallel_tone_mapping_frame_time` |
| Encoder test encodes (first export per session) | < 1 s per hardware encoder | `export::exporter` |

## Long session

`export/tests/soak.rs` (12 minutes here; 8 h to be run by hand): 145 560
preview frames, 24 260 edits with undo/redo, 3 exports; resident memory flat
at 57–63 MB, no child processes left behind (`target/soak.csv`).

## Changes from this review

- The timeline ruler only creates the ticks in view (a one-hour show made
  7 200 ruler elements).
- Memory ceilings for preview stills, timeline thumbnails, GPU video
  textures and export readers (see ARCHITECTURE "Hardening").

## Rerun

```text
cargo nextest run --release -p clipforge-core --test perf --run-ignored all --no-capture
cargo nextest run --release -p clipforge-app --test ui --run-ignored all --no-capture -E 'test(/^perf::/)'
cargo nextest run --release -p clipforge-library perf_import --run-ignored all --no-capture
cargo nextest run --release -p clipforge-render --test perf --run-ignored all --no-capture
cargo nextest run --release -p clipforge-export parallel_tone --run-ignored all --no-capture
```
