# AGENTS.md – how to work in this repository

ClipForge is a native macOS/Windows desktop app (Rust + Slint) that turns
thousands of photos and videos into a slideshow video. Read `docs/PLAN.md`
for the product and architecture; this file is the operating manual.

## Architecture in one paragraph

A Cargo workspace. `core` holds the project model, commands and undo and has
no IO. `media` defines decoder traits and backends. `library` is the SQLite
media catalogue plus thumbnail/proxy cache. `render` is the wgpu compositor
(pure function of project and time). `export` plans encodes and drives an
ffmpeg sidecar process. `jobs` is the vocabulary for cancellable background
work. `platform` wraps OS specifics (and the keychain). `i18n` knows the shipped languages.
`online` talks to network services (ElevenLabs music, ADR-0019).
`retouch` removes objects from photos at full resolution around an inpainting model (ADR-0024).
`app` is the only crate that touches Slint. Anything the user sees follows
`docs/ux/DESIGN.md` (see rule 13). Dependency direction (enforced by
`cargo xtask check-deps`, which also runs as a unit test):

```
app → {core, library, render, export, jobs, platform, i18n, media, online, retouch}
export → {core, render, media, jobs}      render → {core, media}
library → {core, media, jobs, platform}   media → {core}
online → {jobs}                           retouch → {jobs}
platform, jobs, i18n, core → nothing internal
```

## Commands

| Task | Command |
|---|---|
| Everything CI runs | `cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings && cargo nextest run --workspace && cargo test --workspace --doc && cargo xtask check-deps && cargo xtask fixtures --verify && cargo xtask fluent-icons --verify && cargo deny check` |
| Tests only | `cargo nextest run --workspace` (or `cargo test --workspace`) |
| Free disk space | `cargo xtask sweep [--days N]`: deletes superseded build artifacts not used for N days (default 7). Runs automatically at most once a day from the app build script (not on CI; `CLIPFORGE_NO_SWEEP=1` turns it off). `--days 0` is a deep clean (Cargo then rebuilds what it still needs) |
| Soak test (by hand) | `CLIPFORGE_SOAK_MINUTES=480 cargo nextest run --release -p clipforge-export --test soak --run-ignored all --no-capture` → `target/soak.csv` |
| Fuzz longer | `PROPTEST_CASES=100000 cargo nextest run --release --workspace -E 'test(fuzz) \| binary(fuzz_parsers) \| binary(fuzz_project_files)'` (CI runs the same tests with 256–512 cases) |
| One crate | `cargo nextest run -p clipforge-core` |
| UI tests (one binary) | `cargo nextest run -p clipforge-app --test ui` (interaction, accessibility; timing: see docs/perf.md) |
| Run the app | `cargo run -p clipforge-app` (`RUST_LOG=info` for logs) |
| Screenshots for the visual pass | `cargo run -p clipforge-app --bin screenshot` → `target/screenshots/*.png` (offscreen, no window needed) |
| Windows look on a Mac | `CLIPFORGE_SLINT_STYLE=fluent CARGO_TARGET_DIR=target/fluent cargo run -p clipforge-app --bin screenshot -- --out target/screenshots-fluent` |
| Regenerate fixtures | `cargo xtask fixtures` (needs ffmpeg with libx264/libx265) |
| Regenerate icons | `cargo xtask icons` (built-in SVG rasterizer; `iconutil` on macOS for `icon.icns`) |
| Fetch UI icon subset | `cargo xtask fluent-icons` (needs `curl`; add names to `xtask/src/fluent_icons.rs` and `ui/theme.slint`) |
| Licence report | `cargo about generate about.hbs -o target/THIRD_PARTY_LICENSES.html` |
| Package | `cargo build --release -p clipforge-app && cargo packager --release -p clipforge-app` → `dist/` (Windows: `cargo xtask ffmpeg-bundle` first, ADR-0012) |
| Plan a release (CI does this) | `cargo xtask release-plan [--notes FILE]` → version, notes |
| Set the version for a build (CI) | `cargo xtask set-version X.Y.Z` (never committed) |

Tooling: Rust pinned in `rust-toolchain.toml`; `cargo install cargo-nextest cargo-deny cargo-insta cargo-packager` and `cargo install cargo-about --features cli`.

## Rules

1. **Tests first.** Write the failing test, then the minimal code, then
   refactor. Unit tests live next to the code (`#[cfg(test)] mod tests`);
   integration tests in `crates/<name>/tests/`. Use `proptest` for
   invariants, `insta` for snapshots, golden images with tolerance for
   rendering. Never depend on personal media: use `fixtures/`.
2. **Commands are the only way to change a project.** Every user action in
   the editor is a `Command` in `core` with an inverse. Bulk edits are one
   command, one undo step.
3. **No IO, threads, OS or UI code in `core` and `render`.** If you need it,
   you are in the wrong crate. `check-deps` will fail otherwise.
4. **All slow work is a job**: cancellable via `CancellationToken`, reports
   `Progress`, runs off the UI thread, has a `Priority`.
5. **No `unwrap()`, `expect()`, `panic!`, `todo!` outside tests.** Clippy
   denies them. Library errors use `thiserror`; only `app` may use `anyhow`.
6. **`unsafe` only in `media` and `platform`** (FFI), each block with a
   `// SAFETY:` comment. Every other crate has `#![forbid(unsafe_code)]`.
7. **Every user-facing string goes through `@tr()`** in `.slint` files and
   gets a German entry in `crates/app/lang/de/LC_MESSAGES/clipforge-app.po`.
   Strings Rust needs come from the Slint `Strings` global, never from Rust
   literals.
8. **No web technology.** No Tauri, Electron, WebView, HTML/CSS. `cargo deny`
   bans the usual crates.
9. **Time is integer flicks** (`core::Ticks`). No `f64` seconds in the model.
10. **New dependency?** Justify it in the PR/commit message and make sure
    `cargo deny check` passes. Prefer crates already in the tree.
11. **Keep the UI thin.** `.slint` files and Slint callbacks contain no
    domain logic; they call into view models in `app` that are unit-tested
    without a window.
12. **Architecture decisions get an ADR** in `docs/adr/` (copy
    `0000-template.md`). Changing a decision means a new ADR that supersedes
    the old one, not an edit.
13. **UI follows `docs/ux/DESIGN.md`** (ADR-0009), not taste. Before
    designing a feature, look up its topic there and read the linked source
    pages: Fluent 2 / macOS HIG for platform behaviour, Adobe Spectrum for
    editor components and visuals, Primer for workflow patterns and wording,
    NN/G for usability. Write down the behaviour decisions before coding.
    Prefer a Slint `std-widgets` component, then a component modelled on the
    Spectrum / Fluent definition, then a new design. Colours come from
    `Palette` and `ui/theme.slint`, spacing from the 4/8/12/16/24/32/40 scale,
    icons from the Fluent icon subset; the app is dark only. Text buttons
    are `ActionButton`, toolbars are `Bar`, inspector groups are `Section`.
    Every new or changed component gets a row in `ui/gallery.slint`. After
    implementing, render `cargo run -p clipforge-app --bin screenshot`
    (includes `gallery.png` at 2×), LOOK at the PNGs, then run the "After implementing" checklist in
    `DESIGN.md` (NN/G heuristics plus the visual pass) and fix what fails.
    Never call a UI change done without having looked at the screenshots.
    Skills for this: `/ux-prepare` before a feature, `/ux-component-spec`
    for every new or touched component (spec card in `docs/ux/components/`),
    `/ux-review` after the change, `/ux-feature-audit` per feature area.

## Definition of done

- Tests written; green locally on macOS and on Windows CI (no macOS CI
  until 1.0, ADR-0028).
- `cargo fmt`, `cargo clippy -D warnings`, `cargo deny check` clean.
- New strings translated; new commands/jobs documented in
  `docs/ARCHITECTURE.md` if they add a concept.
- UI changes: `docs/ux/DESIGN.md` checklist run and passed; new custom
  components listed in its "ClipForge components" table; shortcuts added to
  `docs/ux/keyboard.md`.
- No performance regression against the budgets in `docs/PLAN.md` §3.4.
- Commit messages: conventional (`feat(core): …`, `fix(library): …`,
  `test(render): …`, `docs: …`, `chore: …`).

## Recipes

**Add a command (core):** add a variant to `Command`, implement `apply` that
returns the inverse, add a proptest case to the "undo restores original"
suite, expose it in the `app` view model, wire a Slint callback.

**Add a transition (render):** add a WGSL shader in `render/shaders/`, a
`TransitionKind` variant, a golden test at progress 0 / 0.5 / 1, a name in
the `.slint` transition palette with `@tr()`, and a German translation.

**Add a UI feature (app):** find the topic in `docs/ux/DESIGN.md` §1 and
read the linked pages; note the behaviour decisions (selection, undo,
feedback, keyboard, empty and error states); write the view-model tests;
build with `std-widgets` or a component from §4; wire `@tr()` strings and
the German `.po`; run the §5 checklist; update `keyboard.md` and
`manual-checks.md`.

**Add an export option:** extend `ExportOptions`, map it in
`EncodePlan::build`, extend the planner tests, then the dialog.

**Add a fixture:** extend `xtask/src/fixtures.rs`, run `cargo xtask fixtures`,
keep the total under 200 KB, commit `fixtures/` and `MANIFEST.txt`.

## Layout

```
crates/core      domain model, commands, time      crates/render    wgpu compositor
crates/media     decoder traits + backends         crates/export    planner + ffmpeg sidecar
crates/library   SQLite catalogue, cache           crates/platform  OS glue
crates/jobs      priorities, cancellation          crates/i18n      languages
crates/online    ElevenLabs client (ADR-0019)
crates/retouch   object removal (ADR-0024)
crates/app       Slint UI (ui/*.slint, lang/*.po)  xtask/           dev tasks
assets/fluent    UI icon subset (generated)        crates/app/ui/theme.slint  design tokens
docs/PLAN.md     the plan                          docs/adr/        decisions
docs/ARCHITECTURE.md  living overview              fixtures/        generated test media
docs/ux/DESIGN.md     design + usability guide    docs/ux/         keyboard map, manual checks
```

<!-- ticket-system:begin -->
## Ticket system

Tickets for this project live in **GitHub Issues** at `Kilghaz/clipforge`
(configured with `/setup-ticket-system` on 2026-10-07). Refine tickets with
`/refine-ticket <id>`, plan new work with `/describe-features`.

| Key | Value |
|---|---|
| System | `github` |
| Location | `Kilghaz/clipforge` |
| Access | `gh CLI` |
| Ticket IDs | `#123` |
| Story / task | labels `story` / `task` (bugs: `bug`) |
| Feature grouping | label `feature:<slug>` |
| Ready for development | label `ready-for-dev` (drafts carry `needs-refinement`) |
| In progress, in review, done | labels `in-progress`, `in-review`; done = issue closed |
| Milestones | GitHub milestones |

Read a ticket: `gh issue view <N> --repo Kilghaz/clipforge --json number,title,body,labels,state,comments`.
Create one: `gh issue create --repo Kilghaz/clipforge --title "<title>" --body-file body.md --label story,needs-refinement,feature:<slug>`.
### Ticket format

Learned by `/create-ticket` from tickets #1, #5 on 2026-10-07; delete this subsection to relearn.

- Titles: English, short noun phrase in user wording, no prefix, optional detail in parentheses (e.g. "Relink missing media (moved folders, another computer)").
- Story sections: User story, Context, Acceptance criteria, Out of scope, Open questions, Related (templates.md; older issues used free-form "What we want" / "Notes").
- Task sections: Goal, Background, Scope, Out of scope, Done when, Risks and notes, Related (#1 used Goal, Why, Scope checklist, Out of scope, References).
- Markers: `story` / `task` / `bug` label, `feature:<slug>` label, `needs-refinement` on drafts, `ready-for-dev` when refined; `enhancement` / `performance` / `accessibility` used as topic labels.
- Drafts: template sections filled from the description, unknowns under Open questions, label `needs-refinement`.
<!-- ticket-system:end -->
