//! Fuzzing the project file format (M8): damaged, truncated or hand-edited
//! project files must be rejected with an error, never a panic; a file that
//! loads must be safe for everything the editor, preview and export do with
//! it. Runs as ordinary tests; `PROPTEST_CASES=100000` fuzzes longer.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use clipforge_core::music::{MusicEnvelope, music_end, placed_spans, song_spans, sound_intervals};
use clipforge_core::project::TitleBackground;
use clipforge_core::timeline::{frame_at, opening_overlap, placements, total_duration};
use clipforge_core::{
    Clip, Command, Crop, CropArea, MediaId, MediaRef, Motion, Music, Project, RefKind, Resolution,
    Song, TextItem, Ticks, Transform, Transition, TransitionKind,
};
use proptest::prelude::*;
use serde_json::Value;

fn media(kind: RefKind, duration: Option<Ticks>) -> MediaRef {
    MediaRef {
        fingerprint_hash: 7,
        size: 7,
        pixel_size: Some((1600, 900)),
        duration,
        captured_at_ms: Some(1_700_000_000_000),
        ..MediaRef::new(MediaId::new(), kind, "/m/file")
    }
}

/// A project using every part of the format: photos with motion and
/// transitions, a trimmed video, a colour card, texts and music.
fn rich_project() -> Project {
    let mut p = Project::new();
    let mut photo = media(RefKind::Photo, None);
    photo.cleaned = Some("/m/file.cleaned.png".into());
    let mut cropped = media(RefKind::Photo, None);
    cropped.crop = Some(CropArea {
        x: 1_000,
        y: 1_000,
        width: 5_000,
        height: 5_000,
    });
    let video = media(RefKind::Video, Some(Ticks::from_seconds(10)));
    let song = media(RefKind::Audio, Some(Ticks::from_seconds(30)));
    let mut p1 = Clip::photo(photo.id, Ticks::from_seconds(3));
    p1.motion = Motion::ZoomIn;
    let mut v = Clip::video(video.id, Ticks::from_seconds(10));
    v.transition_in = Transition {
        kind: TransitionKind::CrossDissolve,
        duration: Ticks::SECOND,
    };
    p1.transform = Transform {
        zoom: 25_000,
        x: -1_500,
        y: 2_500,
        angle: -4_500,
        crop: Crop {
            left: 100,
            top: 200,
            right: 300,
            bottom: 400,
        },
    };
    let p4 = Clip::photo(cropped.id, Ticks::from_seconds(2));
    let mut p3 = Clip::photo(photo.id, Ticks::from_seconds(2));
    p3.transform = Transform {
        zoom: Transform::ZOOM_MAX,
        x: Transform::OFFSET_MAX,
        y: -Transform::OFFSET_MAX,
        angle: Transform::ANGLE_MAX,
        crop: Crop {
            left: Transform::CROP_MAX,
            top: Transform::CROP_MAX,
            right: 0,
            bottom: 0,
        },
    };
    let mut p2 = Clip::photo(photo.id, Ticks::from_seconds(4));
    p2.transition_in = Transition {
        kind: TransitionKind::SlideLeft,
        duration: Ticks::from_millis(500),
    };
    Command::InsertClips {
        entries: vec![
            (
                0,
                Clip::title(TitleBackground::Blue, Ticks::from_seconds(2)),
            ),
            (1, p1),
            (2, v),
            (3, p2),
            (4, p3),
            (5, p4),
        ],
        media: vec![photo, video, cropped],
    }
    .apply(&mut p)
    .unwrap();
    p.export_resolution = Some(Resolution::Uhd4k);
    // Two placed songs: a trimmed one, then one that overlaps it.
    let mut first = Song::at(song.id, Ticks::SECOND);
    first.source_in = Ticks::from_seconds(2);
    first.source_out = Some(Ticks::from_seconds(12));
    let second = Song::at(song.id, Ticks::from_seconds(9));
    Command::SetMusic {
        music: Music {
            songs: vec![first, second],
            ..Music::default()
        },
        media: vec![song],
    }
    .apply(&mut p)
    .unwrap();
    let text = TextItem::new("Summer", Ticks::SECOND, Ticks::from_seconds(3));
    Command::InsertTexts {
        entries: vec![(0, text)],
    }
    .apply(&mut p)
    .unwrap();
    p
}

/// Everything a loaded project goes through in the app, preview and export.
fn exercise(p: &Project) {
    p.validate().unwrap();
    let end = total_duration(&p.clips);
    assert!(end >= Ticks::ZERO);
    let _ = placements(&p.clips);
    let _ = opening_overlap(&p.clips);
    let spans = song_spans(p, end);
    for s in &spans {
        assert!(s.end() >= s.start, "song span runs backwards");
        for at in [s.start, s.start + s.length / 2, s.end()] {
            let g = s.crossfade_at(at.as_seconds_f64());
            assert!(g.is_finite() && (0.0..=1.0).contains(&g), "crossfade {g}");
            let g = s.level_at(at.as_seconds_f64());
            assert!(g.is_finite() && (0.0..=1.0).contains(&g), "level {g}");
        }
    }
    let _ = placed_spans(p, &p.music);
    let _ = music_end(p);
    let _ = sound_intervals(p);
    let env = MusicEnvelope::new(p, end);
    let step = (end.flicks() / 50).max(1);
    let mut t = -step;
    while t <= end.flicks() + step {
        let at = Ticks::from_flicks(t);
        let _ = frame_at(&p.clips, at);
        let g = env.gain_at(at.as_seconds_f64());
        assert!(g.is_finite() && (0.0..=1.0).contains(&g), "gain {g}");
        for text in &p.texts {
            let _ = text.visible_at(at);
        }
        t += step;
    }
    // Saving what was loaded works and loads again.
    let json = p.to_json().unwrap();
    Project::from_json(&json).unwrap();
}

/// Paths to every node of a JSON tree (object keys and array indices).
fn node_paths(v: &Value, prefix: &mut Vec<Value>, out: &mut Vec<Vec<Value>>) {
    out.push(prefix.clone());
    match v {
        Value::Object(map) => {
            for (k, child) in map {
                prefix.push(Value::String(k.clone()));
                node_paths(child, prefix, out);
                prefix.pop();
            }
        }
        Value::Array(items) => {
            for (i, child) in items.iter().enumerate() {
                prefix.push(Value::from(i));
                node_paths(child, prefix, out);
                prefix.pop();
            }
        }
        _ => {}
    }
}

fn node_mut<'a>(mut v: &'a mut Value, path: &[Value]) -> Option<&'a mut Value> {
    for step in path {
        v = match step {
            Value::String(k) => v.get_mut(k.as_str())?,
            Value::Number(n) => v.get_mut(usize::try_from(n.as_u64()?).ok()?)?,
            _ => return None,
        };
    }
    Some(v)
}

/// Values that break assumptions: signs, extremes, wrong types.
fn nasty_value() -> impl Strategy<Value = Value> {
    prop_oneof![
        Just(Value::Null),
        Just(Value::Bool(true)),
        Just(Value::from(0)),
        Just(Value::from(-1)),
        Just(Value::from(i64::MIN)),
        Just(Value::from(i32::MIN)),
        Just(Value::from(i32::MAX)),
        Just(Value::from(i64::MAX)),
        Just(Value::from(u64::MAX)),
        Just(Value::from(1e308)),
        Just(Value::from(-0.5)),
        Just(Value::String(String::new())),
        Just(Value::String("x".repeat(3))),
        Just(Value::Array(vec![])),
        Just(Value::Object(serde_json::Map::new())),
        any::<i64>().prop_map(Value::from),
        any::<u32>().prop_map(Value::from),
        "[a-z_]{0,12}".prop_map(Value::String),
    ]
}

/// What to do to a node.
#[derive(Debug, Clone)]
enum Mutation {
    Replace(u32, Value),
    Remove(u32),
    Duplicate(u32),
}

fn mutation() -> impl Strategy<Value = Mutation> {
    prop_oneof![
        (any::<u32>(), nasty_value()).prop_map(|(i, v)| Mutation::Replace(i, v)),
        any::<u32>().prop_map(Mutation::Remove),
        any::<u32>().prop_map(Mutation::Duplicate),
    ]
}

fn apply(root: &mut Value, m: &Mutation) {
    let mut paths = Vec::new();
    node_paths(root, &mut Vec::new(), &mut paths);
    let pick = |i: u32| paths[i as usize % paths.len()].clone();
    match m {
        Mutation::Replace(i, v) => {
            if let Some(node) = node_mut(root, &pick(*i)) {
                *node = v.clone();
            }
        }
        Mutation::Remove(i) | Mutation::Duplicate(i) => {
            let path = pick(*i);
            let Some((last, parent_path)) = path.split_last() else {
                return;
            };
            let Some(parent) = node_mut(root, parent_path) else {
                return;
            };
            match (parent, last) {
                (Value::Object(map), Value::String(k)) if matches!(m, Mutation::Remove(_)) => {
                    map.remove(k);
                }
                (Value::Array(items), Value::Number(n)) => {
                    let idx = usize::try_from(n.as_u64().unwrap_or(0)).unwrap_or(0);
                    if idx < items.len() {
                        if matches!(m, Mutation::Remove(_)) {
                            items.remove(idx);
                        } else {
                            let copy = items[idx].clone();
                            items.insert(idx, copy);
                        }
                    }
                }
                _ => {}
            }
        }
    }
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: std::env::var("PROPTEST_CASES").ok().and_then(|c| c.parse().ok()).unwrap_or(512),
        failure_persistence: None,
        ..ProptestConfig::default()
    })]

    /// Arbitrary text: an error, never a panic.
    #[test]
    fn arbitrary_text_never_panics(text in ".{0,400}") {
        if let Ok(p) = Project::from_json(&text) {
            exercise(&p);
        }
    }

    /// A valid project with a few random edits (values out of range, wrong
    /// types, removed or duplicated entries): rejected, or safe to use.
    #[test]
    fn damaged_project_files_are_rejected_or_safe(mutations in prop::collection::vec(mutation(), 1..4)) {
        let mut value: Value = serde_json::from_str(&rich_project().to_json().unwrap()).unwrap();
        for m in &mutations {
            apply(&mut value, m);
        }
        if let Ok(p) = Project::from_json(&value.to_string()) {
            exercise(&p);
        }
    }

    /// Cut off anywhere (a crash while writing, a partial download).
    #[test]
    fn truncated_project_files_never_panic(cut in 0usize..4000) {
        let json = rich_project().to_json().unwrap();
        let end = json.char_indices().map(|(i, _)| i).nth(cut).unwrap_or(json.len());
        if let Ok(p) = Project::from_json(&json[..end]) {
            exercise(&p);
        }
    }
}

#[test]
fn the_rich_project_itself_is_valid() {
    exercise(&rich_project());
}

/// Every single node of the rich project set to each extreme in turn
/// (deterministic sweep; debug builds catch overflows as panics).
#[test]
fn every_field_at_every_extreme_is_rejected_or_safe() {
    let base: Value = serde_json::from_str(&rich_project().to_json().unwrap()).unwrap();
    let mut paths = Vec::new();
    node_paths(&base, &mut Vec::new(), &mut paths);
    let extremes = [
        Value::from(i64::MAX),
        Value::from(i64::MIN),
        Value::from(u64::MAX),
        Value::from(-1),
        Value::from(0),
    ];
    for path in &paths {
        for extreme in &extremes {
            let mut v = base.clone();
            if let Some(node) = node_mut(&mut v, path) {
                *node = extreme.clone();
            }
            let text = v.to_string();
            let result = std::panic::catch_unwind(|| {
                if let Ok(p) = Project::from_json(&text) {
                    exercise(&p);
                }
            });
            assert!(result.is_ok(), "{path:?} = {extreme} panics");
        }
    }
}
