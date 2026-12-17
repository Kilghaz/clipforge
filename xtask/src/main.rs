//! Developer tasks. Run with `cargo xtask <command>`.

#![forbid(unsafe_code)]
#![allow(clippy::print_stdout, clippy::print_stderr)]
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

mod deps;
mod ffmpeg_bundle;
mod fixtures;
mod fluent_icons;
mod icons;
mod model;
mod release_plan;
mod sweep;

use anyhow::{Result, bail};

fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let cmd = args.next().unwrap_or_default();
    let rest: Vec<String> = args.collect();
    match cmd.as_str() {
        "check-deps" => deps::check(),
        "fixtures" => fixtures::run(&rest),
        "icons" => icons::run(),
        "fluent-icons" => fluent_icons::run(&rest),
        "ffmpeg-bundle" => ffmpeg_bundle::run(&rest),
        "model" => model::run(&rest),
        "release-plan" => release_plan::run(&rest),
        "set-version" => release_plan::run_set_version(&rest),
        "sweep" => {
            let root = cargo_metadata::MetadataCommand::new()
                .no_deps()
                .exec()?
                .target_directory
                .into_std_path_buf();
            let days: u64 = rest
                .iter()
                .position(|a| a == "--days")
                .and_then(|i| rest.get(i + 1))
                .and_then(|d| d.parse().ok())
                .unwrap_or(7);
            let r = sweep::sweep_locked(&root, std::time::Duration::from_secs(days * 24 * 3600))?;
            println!(
                "removed {} artifacts ({:.1} GB) not used for {days} days and superseded by newer builds",
                r.entries,
                r.bytes as f64 / 1e9
            );
            Ok(())
        }
        _ => {
            eprintln!(
                "usage: cargo xtask <command>\n\n  check-deps        verify the crate dependency direction from docs/PLAN.md\n  fixtures [--verify] generate test media into fixtures/ (needs ffmpeg), or verify the manifest\n  icons             regenerate assets/icons from assets/icon.svg (built-in rasterizer; iconutil on macOS for icon.icns)\n  fluent-icons [--verify] fetch the UI icon subset into assets/fluent (needs curl), or verify it is complete\n  ffmpeg-bundle     fetch the pinned ffmpeg build for the Windows installer into target/ffmpeg-bundle (needs curl, tar)\n  model [--verify]  fetch the pinned MI-GAN object removal model into target/retouch-model (needs curl)\n  release-plan [--notes FILE]  next version and notes from conventional commits since the last v* tag (key=value lines for CI)\n  set-version X.Y.Z  set [workspace.package] version in Cargo.toml (CI release builds)\n  sweep [--days N]  delete superseded build artifacts not used for N days (default 7; also runs daily from the app build)"
            );
            bail!("unknown command {cmd:?}");
        }
    }
}
