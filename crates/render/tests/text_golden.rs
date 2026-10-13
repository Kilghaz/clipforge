//! Golden images of text motions on the CPU path (AGENTS.md rule 1): the
//! GPU comparison skips machines without an adapter, so these pin the CPU
//! picture itself. Small greyscale PGM files in `tests/golden/`, compared
//! with a tolerance (fonts rasterise a little differently per platform).
//! `CLIPFORGE_BLESS=1` rewrites them after an intended change.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stderr,
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation
)]

use std::path::PathBuf;

use clipforge_core::{TextItem, TextMotion, Ticks};
use clipforge_render::Frame;
use clipforge_render::text::TextRenderer;
use clipforge_render::text_motion::{draw_text, text_draw};

const SIZE: (u32, u32) = (160, 90);

/// The block half way through its one-second entrance, in grey.
fn render(kind: TextMotion) -> Vec<u8> {
    let renderer = TextRenderer::with_system_fonts(false);
    let mut item = TextItem::new("Go now!", Ticks::ZERO, Ticks::from_seconds(4));
    item.style.points = 260;
    item.style.bold = true;
    item.enter.kind = kind;
    item.enter.duration = Ticks::SECOND;
    let img = renderer.image(&item, SIZE).unwrap();
    let d = text_draw(&item, &img, Ticks::from_millis(500), SIZE).unwrap();
    let (img, d) = renderer.resolve(&img, d);
    let mut frame = Frame::solid(SIZE.0, SIZE.1, [20, 40, 60]);
    draw_text(&mut frame, &img, &d);
    frame
        .rgba
        .as_chunks::<4>()
        .0
        .iter()
        .map(|p| {
            ((u32::from(p[0]) * 299 + u32::from(p[1]) * 587 + u32::from(p[2]) * 114) / 1000) as u8
        })
        .collect()
}

fn golden_path(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/golden")
        .join(format!("{name}.pgm"))
}

fn write_pgm(path: &PathBuf, grey: &[u8]) {
    let mut out = format!("P5\n{} {}\n255\n", SIZE.0, SIZE.1).into_bytes();
    out.extend_from_slice(grey);
    std::fs::write(path, out).unwrap();
}

fn read_pgm(path: &PathBuf) -> Option<Vec<u8>> {
    let bytes = std::fs::read(path).ok()?;
    let header = format!("P5\n{} {}\n255\n", SIZE.0, SIZE.1);
    bytes.strip_prefix(header.as_bytes()).map(<[u8]>::to_vec)
}

fn check(name: &str, kind: TextMotion) {
    let got = render(kind);
    let path = golden_path(name);
    if std::env::var_os("CLIPFORGE_BLESS").is_some() {
        write_pgm(&path, &got);
        eprintln!("wrote {}", path.display());
        return;
    }
    let want = read_pgm(&path).unwrap_or_else(|| {
        panic!(
            "{} missing or unreadable; run with CLIPFORGE_BLESS=1",
            path.display()
        )
    });
    assert_eq!(want.len(), got.len());
    let mut sum = 0u64;
    let mut off = 0usize;
    for (a, b) in want.iter().zip(&got) {
        let d = a.abs_diff(*b);
        sum += u64::from(d);
        if d > 32 {
            off += 1;
        }
    }
    let n = got.len() as f64;
    let (mean, share) = (sum as f64 / n, off as f64 / n);
    // The picture must not be blank either.
    let ink = got.iter().filter(|g| **g > 80).count();
    assert!(ink > 50, "{name}: text drawn ({ink} bright pixels)");
    assert!(
        mean < 2.0 && share < 0.01,
        "{name}: mean diff {mean:.2}, {:.2} % pixels off",
        share * 100.0
    );
}

#[test]
fn spin_half_way() {
    check("spin_50", TextMotion::Spin);
}

#[test]
fn letter_pop_half_way() {
    check("letter_pop_50", TextMotion::LetterPop);
}

#[test]
fn glitch_half_way() {
    check("glitch_50", TextMotion::Glitch);
}
