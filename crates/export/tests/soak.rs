//! Long-session soak test (M8), run by hand:
//!
//! ```text
//! CLIPFORGE_SOAK_MINUTES=480 cargo nextest run --release -p clipforge-export \
//!     --test soak --run-ignored all --no-capture
//! ```
//!
//! Everything below the UI runs in a loop: random edits with undo and redo,
//! preview renders (GPU when available) with real ffmpeg decoding of the
//! fixture videos, the audio mixer, and every few minutes a short real
//! export. Once a minute it samples resident memory, threads and child
//! processes into `target/soak.csv`, and it fails when memory keeps growing
//! after the warm-up or child processes pile up.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stderr
)]

use std::path::PathBuf;
use std::process::Command as Os;
use std::time::{Duration, Instant};

use clipforge_core::project::{MediaRef, RefKind, TitleBackground};
use clipforge_core::{
    Clip, Command, FrameRate, History, MediaId, Motion, Project, TextItem, Ticks, Transition,
    TransitionKind,
};
use clipforge_export::{EncodePlan, ExportOptions, Exporter, FileSources, TimelineFrames};
use clipforge_jobs::CancellationToken;
use clipforge_media::{Backends, FfmpegLocation};
use clipforge_render::{RenderQuality, best_renderer};

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures")
        .join(name)
}

fn media(name: &str, kind: RefKind, seconds: Option<i64>) -> MediaRef {
    MediaRef {
        id: MediaId::new(),
        kind,
        path: fixture(name),
        fingerprint_hash: 1,
        size: 1,
        pixel_size: Some((320, 180)),
        duration: seconds.map(Ticks::from_seconds),
        captured_at_ms: None,
        hdr: name.contains("hlg"),
        name: name.into(),
        rotate: Default::default(),
        focus: None,
    }
}

/// Photos, both fixture videos, a colour card and a text.
fn project() -> (Project, Vec<MediaRef>) {
    let refs = vec![
        media("photo_landscape.jpg", RefKind::Photo, None),
        media("photo_portrait.png", RefKind::Photo, None),
        media("video_sdr_h264.mp4", RefKind::Video, Some(2)),
        media("video_hlg_hevc.mp4", RefKind::Video, Some(1)),
    ];
    let mut p = Project::new();
    let mut entries = vec![(0, Clip::title(TitleBackground::Blue, Ticks::SECOND))];
    for (i, m) in refs.iter().enumerate() {
        let clip = match m.kind {
            RefKind::Video => Clip::video(m.id, m.duration.unwrap()),
            _ => Clip::photo(m.id, Ticks::from_seconds(2)),
        };
        entries.push((i + 1, clip));
    }
    Command::InsertClips {
        entries,
        media: refs.clone(),
    }
    .apply(&mut p)
    .unwrap();
    Command::InsertTexts {
        entries: vec![(
            0,
            TextItem::new("Soak", Ticks::ZERO, Ticks::from_seconds(3)),
        )],
    }
    .apply(&mut p)
    .unwrap();
    (p, refs)
}

/// Deterministic pseudo-random numbers (no extra dependency).
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: usize) -> usize {
        usize::try_from(self.next() % n.max(1) as u64).unwrap_or(0)
    }
}

/// One random edit (always valid for the current project), applied
/// through the history like the editor does.
fn edit(p: &mut Project, h: &mut History, refs: &[MediaRef], rng: &mut Rng) {
    let n = p.clips.len();
    let cmd = match rng.below(7) {
        0 if n < 40 => {
            let m = &refs[rng.below(refs.len())];
            let clip = match m.kind {
                RefKind::Video => Clip::video(m.id, m.duration.unwrap()),
                _ => Clip::photo(m.id, Ticks::from_seconds(1 + rng.below(4) as i64)),
            };
            Command::InsertClips {
                entries: vec![(rng.below(n + 1), clip)],
                media: vec![],
            }
        }
        1 if n > 3 => Command::RemoveClips {
            indices: vec![rng.below(n)],
        },
        2 => Command::SetTransition {
            indices: vec![rng.below(n)],
            transition: Transition {
                kind: TransitionKind::ALL[rng.below(TransitionKind::ALL.len())],
                duration: Ticks::from_millis(200 + 100 * rng.below(8) as i64),
            },
        },
        3 => Command::SetMotion {
            indices: vec![rng.below(n)],
            motion: [Motion::None, Motion::ZoomIn, Motion::PanLeft][rng.below(3)],
        },
        4 => {
            let _ = h.undo(p);
            return;
        }
        5 => {
            let _ = h.redo(p);
            return;
        }
        _ => {
            let mut order: Vec<usize> = (0..n).collect();
            order.swap(rng.below(n), rng.below(n));
            Command::Reorder { order }
        }
    };
    let _ = h.apply(p, cmd);
}

/// Resident memory (KiB), threads and child processes of this process.
fn sample() -> (u64, u64, u64) {
    let pid = std::process::id().to_string();
    let rss = Os::new("ps")
        .args(["-o", "rss=", "-p", &pid])
        .output()
        .ok()
        .and_then(|o| String::from_utf8_lossy(&o.stdout).trim().parse().ok())
        .unwrap_or(0);
    let threads = if cfg!(target_os = "macos") {
        Os::new("ps")
            .args(["-M", "-p", &pid])
            .output()
            .map(|o| {
                String::from_utf8_lossy(&o.stdout)
                    .lines()
                    .count()
                    .saturating_sub(1) as u64
            })
            .unwrap_or(0)
    } else {
        std::fs::read_dir("/proc/self/task").map_or(0, |d| d.count() as u64)
    };
    let children = Os::new("pgrep")
        .args(["-P", &pid])
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).lines().count() as u64)
        .unwrap_or(0);
    (rss, threads, children)
}

#[test]
#[ignore = "long; run by hand (see the module docs)"]
fn soak() {
    let Some(loc) = FfmpegLocation::discover() else {
        eprintln!("ffmpeg not installed; skipping");
        return;
    };
    let minutes: u64 = std::env::var("CLIPFORGE_SOAK_MINUTES")
        .ok()
        .and_then(|m| m.parse().ok())
        .unwrap_or(2);
    let (mut p, refs) = project();
    let mut h = History::new();
    let mut rng = Rng(0x5eed_c11f_f0e5);
    let renderer = best_renderer();
    let exporter = Exporter::new(loc.ffmpeg.clone()).unwrap();
    let out_dir = tempfile::tempdir().unwrap();
    let csv_path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/soak.csv");
    let mut csv = String::from("minute,rss_kib,threads,children,frames,edits,exports\n");
    eprintln!("soak: {minutes} min with the {} renderer", renderer.name());

    let started = Instant::now();
    let (mut frames, mut edits, mut exports) = (0u64, 0u64, 0u64);
    let mut last_sample = Instant::now() - Duration::from_secs(60);
    let mut last_export = Instant::now();
    let mut rss_samples = Vec::new();
    while started.elapsed() < Duration::from_secs(minutes * 60) {
        // Edit, then scrub and play through part of the show like a user.
        for _ in 0..5 {
            edit(&mut p, &mut h, &refs, &mut rng);
            edits += 1;
        }
        let sources = FileSources::for_project(&p, Backends::discover());
        let end = clipforge_core::timeline::total_duration(&p.clips);
        let start = Ticks::from_flicks(end.flicks() * rng.below(100) as i64 / 100);
        for f in 0..30 {
            let t = start + Ticks::from_frames(f, FrameRate::FPS_30);
            let _ = renderer.render(&p, t, RenderQuality::Preview, &sources);
            frames += 1;
        }
        let mut mixer = clipforge_export::audio::Mixer::new(&p, &sources, start);
        let mut buf = vec![0f32; 4800 * 2];
        let _ = mixer.fill(&mut buf);
        drop(mixer);
        drop(sources);

        if last_export.elapsed() >= Duration::from_secs(180) {
            last_export = Instant::now();
            let sources = FileSources::for_project(&p, Backends::discover());
            let mut plan = EncodePlan::build(
                &ExportOptions::default(),
                p.settings.aspect,
                p.settings.frame_rate,
            );
            let (w, h2) = RenderQuality::Preview.frame_size(p.settings.aspect);
            (plan.width, plan.height, plan.video_bitrate_kbps) = (w, h2, 2_000);
            let mut frames_src =
                TimelineFrames::new(&p, renderer.as_ref(), &sources, RenderQuality::Preview);
            let out = out_dir.path().join(format!("soak-{exports}.mp4"));
            exporter
                .run(
                    &plan,
                    &mut frames_src,
                    None,
                    &out,
                    &CancellationToken::new(),
                    |_| {},
                )
                .unwrap();
            let _ = std::fs::remove_file(&out);
            exports += 1;
        }

        if last_sample.elapsed() >= Duration::from_secs(60) {
            last_sample = Instant::now();
            let minute = started.elapsed().as_secs() / 60;
            let (rss, threads, children) = sample();
            csv.push_str(&format!(
                "{minute},{rss},{threads},{children},{frames},{edits},{exports}\n"
            ));
            let _ = std::fs::write(&csv_path, &csv);
            eprintln!(
                "soak {minute:>3} min: {rss} KiB, {threads} threads, {children} children, {frames} frames, {edits} edits, {exports} exports"
            );
            rss_samples.push(rss);
            assert!(children <= 8, "{children} child processes left running");
        }
    }

    // After the warm-up (first quarter), memory must not keep climbing:
    // the last sample may be at most 25 % above the warm-up peak.
    if rss_samples.len() >= 4 {
        let warm = rss_samples.len() / 4;
        let warm_peak = *rss_samples[..=warm].iter().max().unwrap();
        let last = *rss_samples.last().unwrap();
        assert!(
            last <= warm_peak + warm_peak / 4,
            "memory grew from {warm_peak} KiB to {last} KiB (see {})",
            csv_path.display()
        );
    }
    eprintln!(
        "soak done: {frames} frames, {edits} edits, {exports} exports; {}",
        csv_path.display()
    );
}
