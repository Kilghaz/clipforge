# ClipForge

A fast, native desktop app for macOS and Windows that turns hundreds or
thousands of photos and videos into a slideshow video. Drop files in, bulk
apply durations and transitions, add music, export in Full HD or 4K, with
optional HDR and a YouTube preset.

Built in Rust with [Slint](https://slint.dev) for the UI, wgpu for rendering,
SQLite for the media catalogue and FFmpeg for decoding and encoding. No web
technology.

**Status:** Milestone 0 (foundation). See `docs/PLAN.md` for the roadmap.

## Building

```sh
rustup show                 # picks up rust-toolchain.toml
cargo run -p clipforge-app  # opens the (still empty) app
cargo nextest run --workspace
```

Developer tooling and the full check pipeline are described in `AGENTS.md`.
Packaging (`.app`/`.dmg` on macOS, NSIS installer on Windows):

```sh
cargo install cargo-packager --locked
cargo build --release -p clipforge-app && cargo packager --release -p clipforge-app
```

## Running a CI build

CI builds an NSIS installer (Windows) for every release on `main` (Actions →
run → Artifacts, and the Releases page). There are no macOS builds from CI
until 1.0 (ADR-0028). The builds are not signed by a known publisher, so the
operating system warns once:

- **macOS** (v0.6.3 and earlier, or a `.dmg` you built): open the `.dmg`, drag ClipForge to Applications, start it once.
  macOS says it cannot verify the app. Go to System Settings → Privacy &
  Security, scroll down, click "Open Anyway", confirm. Alternative from a
  terminal: `xattr -dr com.apple.quarantine /Applications/ClipForge.app`.
  This is needed until the app is signed with a Developer ID and notarized
  (see `LICENSES.md` and ADR-0001 for what that would take).
- **Windows:** SmartScreen shows "Windows protected your PC". Click
  "More info" → "Run anyway".

Locally built binaries (`cargo run`, `cargo packager`) never trigger this
because they carry no quarantine flag.

## Licensing

ClipForge is currently a private project without a published licence. If it
is ever distributed, read `LICENSES.md` first: it lists the obligations that
come with Slint, FFmpeg and the video codecs, and what has to happen before a
release. Third-party licence texts are generated with
`cargo about generate about.hbs -o target/THIRD_PARTY_LICENSES.html`.
