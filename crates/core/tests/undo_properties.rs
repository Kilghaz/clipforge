//! Property tests: any sequence of valid commands is exactly undone by
//! replaying the inverses, and invariants hold after every step.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use clipforge_core::{
    Clip, Command, Fit, History, MediaId, MediaRef, Motion, Music, Project, ProjectSettings,
    Quarter, RefKind, Song, TextItem, TextMotion, Ticks, Transform, Transition, TransitionKind,
    project::TitleBackground,
};
use proptest::prelude::*;

fn media(kind: RefKind, duration: Option<Ticks>) -> MediaRef {
    MediaRef {
        fingerprint_hash: 7,
        size: 7,
        pixel_size: Some((1600, 900)),
        duration,
        ..MediaRef::new(MediaId::new(), kind, "/m")
    }
}

/// A project with `photos` photo clips and `videos` video clips.
fn seed(photos: usize, videos: usize) -> Project {
    let mut p = Project::new();
    let photo = media(RefKind::Photo, None);
    let video = media(RefKind::Video, Some(Ticks::from_seconds(10)));
    let mut entries = Vec::new();
    for i in 0..photos {
        entries.push((i, Clip::photo(photo.id, Ticks::from_seconds(3))));
    }
    for i in 0..videos {
        entries.push((photos + i, Clip::video(video.id, Ticks::from_seconds(10))));
    }
    Command::InsertClips {
        entries,
        media: vec![photo, video],
    }
    .apply(&mut p)
    .unwrap();
    p
}

/// Abstract operations; turned into concrete commands against the current
/// project length so they are always valid.
#[derive(Debug, Clone)]
enum Op {
    Insert(u8),
    Remove(Vec<u8>),
    Move(Vec<u8>, u8),
    Duration(Vec<u8>, u8),
    Fit(Vec<u8>, bool),
    Rotate(Vec<u8>),
    Transition(Vec<u8>, u8),
    Trim(u8, u8, u8),
    Settings(u8),
    Motion(Vec<u8>, u8),
    ShuffleTransitions(Vec<u8>, u64),
    ShuffleMotion(Vec<u8>, u64),
    Transform(Vec<u8>, u8, u8),
    ResetTransform(Vec<u8>),
    /// Songs, volume, loop, duck, and a seed for where songs sit and
    /// how they are trimmed.
    Music(u8, u8, bool, bool, u8),
    InsertTitle(u8, u8),
    InsertText(u8, u8, u8),
    InsertTextLane(u8, u8, u8),
    RemoveTextCompacted(u8),
    EditText(u8, u8, u8),
    RemoveText(u8),
    TitleBackground(u8),
    Gaps(Vec<u8>, u8),
    Stretch(u8, u8),
    Info(u8),
    InsertCollage(u8, u8, u8),
    EditCollage(u8, u8, u8),
}

fn op() -> impl Strategy<Value = Op> {
    let idx = proptest::collection::vec(0u8..8, 1..4);
    prop_oneof![
        (0u8..8).prop_map(Op::Insert),
        idx.clone().prop_map(Op::Remove),
        (idx.clone(), 0u8..9).prop_map(|(i, t)| Op::Move(i, t)),
        (idx.clone(), 1u8..10).prop_map(|(i, d)| Op::Duration(i, d)),
        (idx.clone(), any::<bool>()).prop_map(|(i, c)| Op::Fit(i, c)),
        idx.clone().prop_map(Op::Rotate),
        (idx.clone(), 0u8..3).prop_map(|(i, t)| Op::Transition(i, t)),
        (0u8..8, 0u8..5, 1u8..6).prop_map(|(i, a, b)| Op::Trim(i, a, b)),
        (1u8..10).prop_map(Op::Settings),
        (idx.clone(), 0u8..7).prop_map(|(i, m)| Op::Motion(i, m)),
        (idx.clone(), any::<u64>()).prop_map(|(i, s)| Op::ShuffleTransitions(i, s)),
        (idx.clone(), any::<u64>()).prop_map(|(i, s)| Op::ShuffleMotion(i, s)),
        (idx.clone(), any::<u8>(), any::<u8>()).prop_map(|(i, a, b)| Op::Transform(i, a, b)),
        idx.clone().prop_map(Op::ResetTransform),
        (0u8..4, 0u8..=200, any::<bool>(), any::<bool>(), any::<u8>())
            .prop_map(|(n, v, l, d, s)| Op::Music(n, v, l, d, s)),
        (0u8..8, 0u8..5).prop_map(|(i, b)| Op::InsertTitle(i, b)),
        (0u8..20, 1u8..10, 0u8..6).prop_map(|(s, d, f)| Op::InsertText(s, d, f)),
        (0u8..4, 0u8..100, 0u8..26).prop_map(|(i, x, m)| Op::EditText(i, x, m)),
        (0u8..4).prop_map(Op::RemoveText),
        (0u8..20, 1u8..10, 0u8..4).prop_map(|(s, d, l)| Op::InsertTextLane(s, d, l)),
        (0u8..4).prop_map(Op::RemoveTextCompacted),
        (0u8..5).prop_map(Op::TitleBackground),
        (idx, 0u8..5).prop_map(|(i, g)| Op::Gaps(i, g)),
        (0u8..8, 0u8..5).prop_map(|(i, g)| Op::Stretch(i, g)),
        any::<u8>().prop_map(Op::Info),
        (0u8..8, 0u8..7, 1u8..12).prop_map(|(i, n, d)| Op::InsertCollage(i, n, d)),
        (0u8..8, any::<u8>(), 0u8..3).prop_map(|(i, s, sp)| Op::EditCollage(i, s, sp)),
    ]
}

fn pick(indices: &[u8], len: usize) -> Vec<usize> {
    let mut v: Vec<usize> = indices
        .iter()
        .map(|i| usize::from(*i) % len.max(1))
        .filter(|i| *i < len)
        .collect();
    v.sort_unstable();
    v.dedup();
    v
}

/// The indices in `idx` that point at photo clips.
fn photos_among(p: &Project, idx: Vec<usize>) -> Vec<usize> {
    idx.into_iter().filter(|&k| p.clips[k].is_photo()).collect()
}

/// Converts an op into a command valid for `p`, or `None` to skip.
fn concrete(op: &Op, p: &Project) -> Option<Command> {
    let len = p.clips.len();
    let photo_id = p.media.values().find(|m| m.kind == RefKind::Photo)?.id;
    let video_id = p
        .media
        .values()
        .find(|m| m.kind == RefKind::Video)
        .map(|m| m.id);
    Some(match op {
        Op::InsertCollage(at, n, secs) => {
            let n = usize::from(*n);
            // Every second picture is the video when there is one.
            let slots = (0..n)
                .map(|k| {
                    if k % 2 == 1 {
                        video_id.unwrap_or(photo_id)
                    } else {
                        photo_id
                    }
                })
                .collect();
            let collage = clipforge_core::Collage {
                layout: clipforge_core::CollageLayout::for_count(n)[0],
                slots,
                background: TitleBackground::Blue,
                spacing: clipforge_core::CollageSpacing::Wide,
                framing: Vec::new(),
            };
            let clip = Clip::collage(collage, Ticks::from_seconds(i64::from(*secs)));
            if p.collage_limit(&clip).is_some_and(|l| clip.duration() > l) {
                return None;
            }
            Command::InsertClips {
                entries: vec![(usize::from(*at) % (len + 1), clip)],
                media: vec![],
            }
        }
        Op::EditCollage(i, seed, spacing) => {
            let index = usize::from(*i) % len.max(1);
            let mut collage = p.clips.get(index)?.as_collage()?.clone();
            // Rotate the slots, pick another layout of the same count.
            let n = collage.slots.len();
            collage.slots.rotate_left(usize::from(*seed) % n.max(1));
            let layouts = clipforge_core::CollageLayout::for_count(n);
            collage.layout = layouts[usize::from(*seed) % layouts.len()];
            collage.spacing = clipforge_core::CollageSpacing::from_index(usize::from(*spacing));
            // Random valid framing: photos turn and transform, videos only turn.
            collage.framing.clear();
            for (cell, id) in collage.slots.clone().into_iter().enumerate() {
                let k = seed.wrapping_add(u8::try_from(cell).unwrap_or(0).wrapping_mul(37));
                let turn = match k % 4 {
                    0 => Quarter::None,
                    1 => Quarter::Cw90,
                    2 => Quarter::Cw180,
                    _ => Quarter::Cw270,
                };
                let is_video = p.media.get(&id).is_some_and(|m| m.kind == RefKind::Video);
                let transform = if is_video || k % 3 == 0 {
                    Transform::IDENTITY
                } else {
                    Transform {
                        zoom: 10_000 + u32::from(k) * 100,
                        x: i32::from(k) * 10 - 1_000,
                        y: 500 - i32::from(k) * 5,
                        angle: i32::from(k) * 20,
                        ..Transform::IDENTITY
                    }
                };
                collage.set_framing(cell, clipforge_core::CellFraming { turn, transform });
            }
            Command::SetCollage { index, collage }
        }
        Op::Insert(at) => Command::InsertClips {
            entries: vec![(
                usize::from(*at) % (len + 1),
                Clip::photo(photo_id, Ticks::from_seconds(2)),
            )],
            media: vec![],
        },
        Op::Remove(i) => {
            let idx = pick(i, len);
            if idx.is_empty() {
                return None;
            }
            Command::RemoveClips { indices: idx }
        }
        Op::Move(i, to) => Command::move_clips(len, &pick(i, len), usize::from(*to) % (len + 1))?,
        Op::Duration(i, d) => {
            let idx: Vec<usize> = pick(i, len)
                .into_iter()
                .filter(|&k| p.clips[k].is_still())
                .collect();
            if idx.is_empty() {
                return None;
            }
            Command::SetPhotoDuration {
                indices: idx,
                duration: Ticks::from_seconds(i64::from(*d)),
            }
        }
        Op::Fit(i, cover) => {
            let idx = pick(i, len);
            if idx.is_empty() {
                return None;
            }
            Command::SetFit {
                indices: idx,
                fit: if *cover { Fit::Cover } else { Fit::Contain },
            }
        }
        Op::Rotate(i) => {
            let idx = pick(i, len);
            if idx.is_empty() {
                return None;
            }
            Command::SetRotate {
                indices: idx,
                rotate: Quarter::Cw90,
            }
        }
        Op::Transition(i, t) => {
            let idx = pick(i, len);
            if idx.is_empty() {
                return None;
            }
            let kind = [
                TransitionKind::Cut,
                TransitionKind::CrossDissolve,
                TransitionKind::FadeThroughBlack,
            ][usize::from(*t)];
            Command::SetTransition {
                indices: idx,
                transition: Transition {
                    kind,
                    duration: Ticks::from_millis(700),
                },
            }
        }
        Op::Trim(i, a, b) => {
            if len == 0 {
                return None;
            }
            let k = usize::from(*i) % len;
            if !p.clips[k].is_video() {
                return None;
            }
            let in_point = Ticks::from_seconds(i64::from(*a));
            Command::SetTrim {
                index: k,
                in_point,
                out_point: in_point + Ticks::from_seconds(i64::from(*b)),
            }
        }
        Op::Settings(d) => Command::SetSettings {
            settings: ProjectSettings {
                default_photo_duration: Ticks::from_seconds(i64::from(*d)),
                ..ProjectSettings::default()
            },
        },
        Op::Motion(i, m) => {
            let idx: Vec<usize> = pick(i, len)
                .into_iter()
                .filter(|&k| p.clips[k].is_photo())
                .collect();
            if idx.is_empty() {
                return None;
            }
            Command::SetMotion {
                indices: idx,
                motion: Motion::from_index(usize::from(*m)),
            }
        }
        Op::ShuffleTransitions(i, seed) => {
            let idx = pick(i, len);
            if idx.is_empty() {
                return None;
            }
            Command::SetTransitionEach {
                entries: clipforge_core::shuffle::transitions(&idx, Ticks::from_millis(600), *seed),
            }
        }
        Op::ShuffleMotion(i, seed) => {
            let idx: Vec<usize> = pick(i, len)
                .into_iter()
                .filter(|&k| p.clips[k].is_photo())
                .collect();
            if idx.is_empty() {
                return None;
            }
            Command::SetMotionEach {
                entries: clipforge_core::shuffle::motions(&idx, *seed),
            }
        }
        Op::Transform(i, a, b) => {
            let idx = photos_among(p, pick(i, len));
            if idx.is_empty() {
                return None;
            }
            let (a, b) = (i32::from(*a), i32::from(*b));
            let t = Transform {
                zoom: u32::try_from(a * 600).unwrap_or(10_000),
                x: (a - 128) * 200,
                y: (b - 128) * 200,
                angle: (a - b) * 150,
                crop: clipforge_core::Crop {
                    left: u16::try_from(a * 30).unwrap_or(0),
                    top: u16::try_from(b * 30).unwrap_or(0),
                    right: u16::try_from(b * 40).unwrap_or(0),
                    bottom: u16::try_from(a * 40).unwrap_or(0),
                },
            }
            .clamped();
            Command::SetTransform {
                entries: idx.into_iter().map(|k| (k, t)).collect(),
            }
        }
        Op::ResetTransform(i) => {
            let idx = photos_among(p, pick(i, len));
            if idx.is_empty() {
                return None;
            }
            Command::SetTransform {
                entries: idx.into_iter().map(|k| (k, Transform::IDENTITY)).collect(),
            }
        }
        Op::Music(songs, volume, looped, duck, seed) => Command::SetMusic {
            music: Music {
                songs: (0..*songs)
                    .map(|k| {
                        // Spread out (no overlaps) and trimmed by the seed.
                        let mut s = Song::at(
                            photo_id,
                            Ticks::from_seconds(i64::from(k) * 100 + i64::from(*seed % 50)),
                        );
                        s.source_in = Ticks::from_millis(i64::from(*seed) * 10);
                        s.source_out = (seed % 2 == 0)
                            .then(|| s.source_in + Ticks::from_seconds(i64::from(seed % 7) + 1));
                        s
                    })
                    .collect(),
                volume_percent: u16::from(*volume).min(Music::MAX_VOLUME),
                fade_in: Ticks::from_millis(i64::from(*volume) * 10),
                looped: *looped,
                duck: *duck,
                ..Music::default()
            },
            media: vec![],
        },
        Op::InsertTitle(at, bg) => Command::InsertClips {
            entries: vec![(
                usize::from(*at) % (len + 1),
                Clip::title(
                    TitleBackground::from_index(usize::from(*bg)),
                    Ticks::from_seconds(3),
                ),
            )],
            media: vec![],
        },
        Op::InsertText(start, secs, font) => {
            let mut t = TextItem::new(
                "text",
                Ticks::from_seconds(i64::from(*start)),
                Ticks::from_seconds(i64::from(*secs)),
            );
            t.style.font = clipforge_core::BUNDLED_FONTS[usize::from(*font) % 6].to_owned();
            Command::InsertTexts {
                entries: vec![(p.texts.len(), t)],
            }
        }
        Op::InsertTextLane(start, secs, lane) => {
            let mut t = TextItem::new(
                "text",
                Ticks::from_seconds(i64::from(*start)),
                Ticks::from_seconds(i64::from(*secs)),
            );
            t.lane = *lane;
            Command::InsertTexts {
                entries: vec![(p.texts.len(), t)],
            }
        }
        Op::RemoveTextCompacted(i) => {
            if p.texts.is_empty() {
                return None;
            }
            let k = usize::from(*i) % p.texts.len();
            let mut after = p.texts.clone();
            after.remove(k);
            let compact = clipforge_core::compact_lanes(&after);
            let remove = Command::RemoveTexts { indices: vec![k] };
            if compact.is_empty() {
                remove
            } else {
                Command::Batch {
                    commands: vec![remove, Command::SetTexts { entries: compact }],
                }
            }
        }
        Op::EditText(i, x, motion) => {
            if p.texts.is_empty() {
                return None;
            }
            let k = usize::from(*i) % p.texts.len();
            let mut t = p.texts[k].clone();
            t.x = i32::from(*x) * 100;
            t.text.push('!');
            t.enter.kind = TextMotion::from_index(usize::from(*motion));
            Command::SetTexts {
                entries: vec![(k, t)],
            }
        }
        Op::RemoveText(i) => {
            if p.texts.is_empty() {
                return None;
            }
            Command::RemoveTexts {
                indices: vec![usize::from(*i) % p.texts.len()],
            }
        }
        Op::Gaps(indices, secs) => {
            let idx = pick(indices, len);
            if idx.is_empty() {
                return None;
            }
            // 0 re-attaches; otherwise -1 s .. +3 s.
            Command::SetOffsets {
                entries: idx
                    .into_iter()
                    .map(|i| {
                        (
                            i,
                            (*secs > 0).then(|| Ticks::from_seconds(i64::from(*secs) - 2)),
                        )
                    })
                    .collect(),
            }
        }
        // An in-place edit: a clip with a new offset and, for stills, a new
        // length (what a trim in the timeline produces).
        Op::Info(n) => Command::SetProjectInfo {
            title: format!("Show {n}"),
            event_date_ms: (n % 2 == 0).then_some(i64::from(*n) * 86_400_000),
        },
        Op::Stretch(i, secs) => {
            let i = usize::from(*i) % len.max(1);
            let mut c = p.clips.get(i)?.clone();
            c.offset = Some(Ticks::from_millis(i64::from(*secs) * 500 - 1_000));
            if c.is_still() {
                c.set_still_duration(Ticks::from_seconds(1 + i64::from(*secs)));
            }
            Command::UpdateClips {
                entries: vec![(i, c)],
            }
        }
        Op::TitleBackground(bg) => {
            let idx: Vec<usize> = (0..len).filter(|&k| p.clips[k].is_title()).collect();
            if idx.is_empty() {
                return None;
            }
            Command::SetTitleBackground {
                indices: idx,
                background: TitleBackground::from_index(usize::from(*bg)),
            }
        }
    })
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(200))]

    #[test]
    fn inverses_restore_the_original(photos in 0usize..5, videos in 0usize..3, ops in proptest::collection::vec(op(), 0..25)) {
        let mut p = seed(photos, videos);
        let original = p.clone();
        let mut inverses = Vec::new();
        for op in &ops {
            let Some(cmd) = concrete(op, &p) else { continue };
            let inv = cmd.apply(&mut p).expect("concrete commands are valid");
            prop_assert!(p.validate().is_ok(), "invariant broken after {op:?}: {:?}", p.validate());
            // Anchored texts sit on their clip after every step.
            let places = clipforge_core::timeline::placements(&p.clips);
            for t in &p.texts {
                let Some(a) = t.anchor else { continue };
                let Some(i) = p.index_of(a.clip) else { continue };
                let origin = match p.clips[i].source {
                    clipforge_core::ClipSource::Video { in_point, .. } => places[i].start - in_point,
                    _ => places[i].start,
                };
                prop_assert_eq!(t.start, (origin + a.offset).max(Ticks::ZERO), "text off its clip after {:?}", op);
            }
            inverses.push(inv);
        }
        for inv in inverses.into_iter().rev() {
            inv.apply(&mut p).unwrap();
        }
        prop_assert_eq!(p, original);
    }

    #[test]
    fn history_undo_all_then_redo_all_is_identity(photos in 1usize..5, ops in proptest::collection::vec(op(), 1..15)) {
        let mut p = seed(photos, 1);
        let original = p.clone();
        let mut h = History::new();
        let mut applied = 0;
        for op in &ops {
            if let Some(cmd) = concrete(op, &p) {
                h.apply(&mut p, cmd).unwrap();
                applied += 1;
            }
        }
        let edited = p.clone();
        for _ in 0..applied {
            prop_assert!(h.undo(&mut p).is_some());
        }
        prop_assert_eq!(&p, &original);
        prop_assert!(!h.is_dirty());
        for _ in 0..applied {
            prop_assert!(h.redo(&mut p).is_some());
        }
        prop_assert_eq!(p, edited);
    }

    #[test]
    fn json_round_trip_after_edits(photos in 0usize..4, ops in proptest::collection::vec(op(), 0..10)) {
        let mut p = seed(photos, 1);
        for op in &ops {
            if let Some(cmd) = concrete(op, &p) {
                cmd.apply(&mut p).unwrap();
            }
        }
        let json = p.to_json().unwrap();
        let back = Project::from_json(&json).unwrap();
        p.prune_media();
        // Loading closes lane gaps that a plain removal leaves.
        for (i, t) in clipforge_core::compact_lanes(&p.texts) {
            p.texts[i] = t;
        }
        prop_assert_eq!(back, p);
    }
}

#[test]
fn removing_a_middle_lane_and_compacting_is_one_undo_step() {
    let mut p = Project::new();
    for lane in 0u8..3 {
        let mut t = TextItem::new("t", Ticks::ZERO, Ticks::from_seconds(2));
        t.lane = lane;
        p.texts.push(t);
    }
    let before = p.clone();
    let mut after = p.texts.clone();
    after.remove(1);
    let compact = clipforge_core::compact_lanes(&after);
    let cmd = Command::Batch {
        commands: vec![
            Command::RemoveTexts { indices: vec![1] },
            Command::SetTexts { entries: compact },
        ],
    };
    let inverse = cmd.apply(&mut p).unwrap();
    assert_eq!(p.texts.iter().map(|t| t.lane).collect::<Vec<_>>(), [0, 1]);
    assert_eq!(p.texts[1].id, before.texts[2].id, "old order kept");
    inverse.apply(&mut p).unwrap();
    assert_eq!(p, before);
}
