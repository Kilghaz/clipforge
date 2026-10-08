//! Keeps every ffmpeg / ffprobe spawn in `media` and `export` behind
//! `clipforge_media::quiet_command`, so no console window flashes on Windows.

use std::path::Path;

/// `"path:line"` for every line that calls `Command::new(` (also
/// `process::Command::new(`), ignoring `//` comment lines.
fn stray_spawns(path: &str, source: &str) -> Vec<String> {
    source
        .lines()
        .enumerate()
        .filter(|(_, line)| !line.trim_start().starts_with("//") && line.contains("Command::new("))
        .map(|(i, _)| format!("{path}:{}", i + 1))
        .collect()
}

fn scan_dir(dir: &Path, skip: &Path, hits: &mut Vec<String>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        hits.push(format!("{}: cannot read directory", dir.display()));
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            scan_dir(&path, skip, hits);
        } else if path.extension().is_some_and(|e| e == "rs") && path != skip {
            let source = std::fs::read_to_string(&path).unwrap_or_default();
            hits.extend(stray_spawns(&path.display().to_string(), &source));
        }
    }
}

#[test]
fn the_scanner_finds_a_stray_spawn() {
    let bad = "fn f() {\n    let c = Command::new(\"ffmpeg\");\n}\n";
    assert_eq!(stray_spawns("a.rs", bad), vec!["a.rs:2".to_string()]);
    let qualified = "let c = std::process::Command::new(\"x\");";
    assert_eq!(stray_spawns("b.rs", qualified).len(), 1);
    let good = "let c = quiet_command(\"ffmpeg\");\n// Command::new(\"x\") is banned\n";
    assert!(stray_spawns("c.rs", good).is_empty());
}

#[test]
fn media_and_export_spawn_only_through_quiet_command() {
    let media_src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let export_src = Path::new(env!("CARGO_MANIFEST_DIR")).join("../export/src");
    let skip = media_src.join("spawn.rs");
    let mut hits = Vec::new();
    scan_dir(&media_src, &skip, &mut hits);
    scan_dir(&export_src, &skip, &mut hits);
    assert!(
        hits.is_empty(),
        "stray Command::new, use clipforge_media::quiet_command:\n{}",
        hits.join("\n")
    );
}
