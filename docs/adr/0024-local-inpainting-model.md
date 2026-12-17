# ADR-0024: Object removal runs a local MI-GAN model through tract

Date: 2026-12-17
Status: Accepted

## Context

Tickets #28 and #36 add "remove objects" to photos. The fill must work
offline from the first start, so ADR-0019 (online services with the user's
own key) is not touched: there is no online service here. A model has to ship
with the app and a runtime has to run it on macOS and Windows CPUs. Rule 8
rules out web technology; `cargo deny` bans `openssl-sys`.

## Decision

- **Model:** MI-GAN 512 (Places2), the authors' pre-converted ONNX pipeline,
  Hugging Face `andraniksargsyan/migan`, commit
  `406830d0fa60666da0071c342ad2fbc8f30c5c64`, file `migan.onnx`
  (29 546 882 bytes, SHA-256
  `593eba0b7e04730f1b61c0a3cbca68d97d8d6a7ff5c6a44a7b9d7fcd880fc5ae`).
  Inputs: `image` uint8 `[1,3,H,W]`, `mask` uint8 `[1,1,H,W]` (255 known, 0
  to fill); output: the filled uint8 image. The weights are MIT licensed
  (Picsart AI Research; `LICENSE-WEIGHTS` in the MI-GAN repository and
  `LICENSE` of the Hugging Face repository, SHA-256
  `13348eaaebc0b07b0faf3a92db04e0858737713a917d064b599c87cac05b571f`).
  The pipeline's later upload `migan_pipeline_v2.onnx` (28 079 181 bytes,
  SHA-256 `6f1f3530...c48c40b`, same licence) is not used: tract cannot
  translate it (see below).
- **Runtime:** `tract-onnx` 0.23 (pure Rust, Apache-2.0 or MIT), by the
  measurements below and the rule "tract unless it cannot run MI-GAN or ort
  is more than 2x faster". The runtime lives in `clipforge-retouch`
  (`app -> retouch -> jobs`); `Inpainter` stays a trait so a runtime can be
  swapped without touching the pipeline.
- **Pipeline:** `clipforge_retouch::remove` crops a padded square around the
  mask, feeds the model exactly 512x512, and blends the result back at full
  resolution only where the mask is set (all other pixels stay bit-identical).
  The model's own crop/resize runs on an already square 512x512 input.
- **Storage:** cleaned photos are lossless PNG files in `<data>/cleaned/`.
  An idle sweep deletes files no media item references. The library keeps the
  reference like ADR-0013 / ADR-0015 do for proxies and thumbnails.
- **Packaging:** `cargo xtask model` downloads the model into
  `target/retouch-model/` (with `MI-GAN-LICENSE.txt`), checks the pinned
  SHA-256 and skips an already valid file. Downloads land in
  `target/retouch-model-download/` and only verified files are copied. CI runs
  it before packaging; the folder is bundled as the resource `models/`, found
  by `model_path()`. The model is never committed (about 28 MB, same
  precedent as the ffmpeg bundle in ADR-0012). The installer grows by about
  28 MB.
- HDR and gain maps are lost in a cleaned photo (the PNG is 8-bit SDR).
- The model works offline from the first start: nothing is fetched at run time.

## Spike

24 MP picture (6000x4000, upscaled `fixtures/photo_landscape.jpg`), 400x300
px elliptical mask, end to end through `remove`, release build, Apple
Silicon Mac (macOS), 6 build jobs, median of 5 after one warm-up run.

| Runtime | Model file | Load | First run | Median | Peak RSS |
|---|---|---|---|---|---|
| tract 0.23.11 | `migan.onnx` | 111 ms | 379 ms | 358 ms | 0.71 GB |
| tract 0.23.11 | `migan_pipeline_v2.onnx` | fails: `Reshape` with a symbolic size cannot be translated | | | |
| ort 2.0.0-rc.15 (static ONNX Runtime 1.31) | `migan.onnx` | 802 ms | 614 ms | 532 ms | 1.70 GB |
| ort 2.0.0-rc.15 | `migan_pipeline_v2.onnx` | 812 ms | 671 ms | 546 ms | 2.37 GB |
| Windows (`retouch-bench` workflow) | | to be filled from the retouch-bench workflow run | | | |

tract is faster than ort here, so the rule picks tract. Further points
against ort: it is a release candidate; its build downloads a prebuilt
ONNX Runtime from a third-party CDN; linking it on macOS needed an extra
`libclang_rt.osx.a` linker argument; peak memory is 2-3x higher.

## Consequences

- Pure Rust: no native library to sign, bundle or download at build time.
- The v1 file is pinned by hash and commit, so a changed upstream cannot
  change what ships. Moving to `migan_pipeline_v2.onnx` or another model needs
  a tract version that translates it, or a new ADR choosing ort.
- tract adds compile time and binary size; accepted for an offline model.
- CPU only; the 24 MP case takes well under a second on a current Mac. The
  Windows number is open until the benchmark workflow has run.
- The MI-GAN licence text must appear in the licence report (cargo about only
  covers crates; ST-26).
