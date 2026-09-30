//! Timing against the PLAN.md §3.4 budgets, run by hand:
//! `cargo nextest run --release -p clipforge-core --test perf --run-ignored all --no-capture`
//! Results are recorded in `docs/perf.md`.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stderr,
    clippy::cast_precision_loss
)]

use std::time::Instant;

use clipforge_core::{
    Clip, Command, History, MediaId, MediaRef, Motion, Project, RefKind, TextItem, Ticks,
    Transition, TransitionKind,
};

fn media(kind: RefKind, duration: Option<Ticks>) -> MediaRef {
    MediaRef {
        id: MediaId::new(),
        kind,
        path: "/Users/someone/Pictures/2024/Summer/IMG_0001.HEIC".into(),
        fingerprint_hash: 7,
        size: 7,
        pixel_size: Some((4032, 3024)),
        duration,
        captured_at_ms: Some(1_720_000_000_000),
        hdr: false,
        name: "IMG_0001.HEIC".into(),
        rotate: Default::default(),
        focus: None,
    }
}

/// 1 000 clips (900 photos, 100 videos, each its own file) and 50 texts.
fn big_project() -> Project {
    let mut p = Project::new();
    let mut refs = Vec::new();
    let mut entries = Vec::new();
    for i in 0..1_000 {
        let m = if i % 10 == 9 {
            media(RefKind::Video, Some(Ticks::from_seconds(20)))
        } else {
            media(RefKind::Photo, None)
        };
        let clip = match m.kind {
            RefKind::Video => Clip::video(m.id, Ticks::from_seconds(20)),
            _ => Clip::photo(m.id, Ticks::from_seconds(4)),
        };
        entries.push((i, clip));
        refs.push(m);
    }
    Command::InsertClips {
        entries,
        media: refs,
    }
    .apply(&mut p)
    .unwrap();
    let texts = (0..50)
        .map(|i| {
            (
                i,
                TextItem::new(
                    format!("Text {i}"),
                    Ticks::from_seconds(i as i64 * 60),
                    Ticks::from_seconds(4),
                ),
            )
        })
        .collect();
    Command::InsertTexts { entries: texts }
        .apply(&mut p)
        .unwrap();
    p
}

fn time<T>(label: &str, runs: u32, mut f: impl FnMut() -> T) -> f64 {
    let _ = f(); // warm-up
    let start = Instant::now();
    for _ in 0..runs {
        std::hint::black_box(f());
    }
    let ms = start.elapsed().as_secs_f64() * 1000.0 / f64::from(runs);
    eprintln!("{label:<52} {ms:8.2} ms");
    ms
}

#[test]
#[ignore = "timing, run by hand"]
fn project_save_and_bulk_commands_with_1000_clips() {
    let mut p = big_project();
    let all: Vec<usize> = (0..p.clips.len()).collect();
    let save = time("save 1 000 clips (to_json)", 20, || p.to_json().unwrap());
    let json = p.to_json().unwrap();
    eprintln!("  project file: {} KiB", json.len() / 1024);
    let load = time("open 1 000 clips (from_json + validate)", 20, || {
        Project::from_json(&json).unwrap()
    });
    let mut h = History::new();
    let mut bulk = |label: &str, cmd: Command| {
        let mut worst = 0f64;
        for _ in 0..5 {
            let start = Instant::now();
            h.apply(&mut p, cmd.clone()).unwrap();
            let apply = start.elapsed().as_secs_f64() * 1000.0;
            let start = Instant::now();
            h.undo(&mut p).unwrap();
            let undo = start.elapsed().as_secs_f64() * 1000.0;
            worst = worst.max(apply).max(undo);
        }
        eprintln!("{label:<52} {worst:8.2} ms (worst apply/undo)");
        worst
    };
    let w1 = bulk(
        "bulk: transition on all 1 000 clips",
        Command::SetTransition {
            indices: all.clone(),
            transition: Transition {
                kind: TransitionKind::CrossDissolve,
                duration: Ticks::SECOND,
            },
        },
    );
    let photos: Vec<usize> = all.iter().copied().filter(|i| i % 10 != 9).collect();
    let w2 = bulk(
        "bulk: duration of 900 photos",
        Command::SetPhotoDuration {
            indices: photos.clone(),
            duration: Ticks::from_seconds(3),
        },
    );
    let w3 = bulk(
        "bulk: Ken Burns on 900 photos",
        Command::SetMotion {
            indices: photos,
            motion: Motion::ZoomIn,
        },
    );
    let w4 = bulk(
        "bulk: remove 500 clips",
        Command::RemoveClips {
            indices: (0..500).collect(),
        },
    );
    let timeline = time("timeline placements for 1 000 clips", 50, || {
        clipforge_core::timeline::placements(&p.clips)
    });
    eprintln!("budgets: save < 50 ms, bulk command < 50 ms (incl. UI)");
    assert!(save < 50.0 && load < 200.0, "project file too slow");
    assert!(
        [w1, w2, w3, w4].iter().all(|w| *w < 50.0),
        "bulk command too slow"
    );
    assert!(timeline < 5.0);
}
