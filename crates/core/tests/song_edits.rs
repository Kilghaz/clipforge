//! Property tests: whatever the music lane edits produce (moves, trims,
//! splits, new songs) is music `SetMusic` accepts: starts at or after zero,
//! trims inside their files, never three songs at once.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use clipforge_core::music::{
    SongEdge, add_songs, move_songs, split_songs, too_many_at_once, trim_song,
};
use clipforge_core::{Command, MediaId, MediaRef, Music, Project, RefKind, Ticks};
use proptest::prelude::*;

#[derive(Clone, Debug)]
enum Op {
    /// Songs picked by the bit mask move by the milliseconds.
    Move(u8, i64),
    /// Song (index modulo count), start or end edge, milliseconds.
    Trim(u8, bool, i64),
    /// Songs picked by the bit mask split at the millisecond.
    Split(u8, i64),
    /// A song of that many seconds (`None`: unknown) dropped at the
    /// millisecond (`None`: after the last).
    Add(Option<u8>, Option<i64>),
}

fn op() -> impl Strategy<Value = Op> {
    prop_oneof![
        (any::<u8>(), -60_000i64..60_000).prop_map(|(m, d)| Op::Move(m, d)),
        (any::<u8>(), any::<bool>(), -30_000i64..30_000).prop_map(|(i, e, d)| Op::Trim(i, e, d)),
        (any::<u8>(), 0i64..90_000).prop_map(|(m, t)| Op::Split(m, t)),
        (
            proptest::option::weighted(0.8, 1u8..30),
            proptest::option::of(-5_000i64..90_000)
        )
            .prop_map(|(s, at)| Op::Add(s, at)),
    ]
}

fn audio(secs: Option<u8>) -> MediaRef {
    MediaRef {
        duration: secs.map(|s| Ticks::from_seconds(i64::from(s))),
        ..MediaRef::new(MediaId::new(), RefKind::Audio, "/song")
    }
}

fn picked(music: &Music, mask: u8) -> Vec<clipforge_core::SongId> {
    music
        .songs
        .iter()
        .enumerate()
        .filter(|(i, _)| mask & (1 << (i % 8)) != 0)
        .map(|(_, s)| s.id)
        .collect()
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    #[test]
    fn song_edits_always_give_valid_music(ops in proptest::collection::vec(op(), 1..24)) {
        let mut p = Project::new();
        for op in ops {
            let ms = Ticks::from_millis;
            let (music, media) = match op {
                Op::Move(mask, d) => {
                    let ids = picked(&p.music, mask);
                    (move_songs(&p, &p.music, &ids, ms(d)), Vec::new())
                }
                Op::Trim(i, start, d) => {
                    if p.music.songs.is_empty() {
                        continue;
                    }
                    let id = p.music.songs[usize::from(i) % p.music.songs.len()].id;
                    let edge = if start { SongEdge::Start } else { SongEdge::End };
                    (trim_song(&p, &p.music, id, edge, ms(d)), Vec::new())
                }
                Op::Split(mask, at) => {
                    let ids = picked(&p.music, mask);
                    match split_songs(&p, &p.music, &ids, ms(at)) {
                        Some(m) => (m, Vec::new()),
                        None => continue,
                    }
                }
                Op::Add(secs, at) => {
                    let r = audio(secs);
                    (add_songs(&p, &p.music, std::slice::from_ref(&r), at.map(ms)), vec![r])
                }
            };
            prop_assert!(music.songs.iter().all(|s| s.start >= Ticks::ZERO));
            let set = Command::SetMusic { music: music.clone(), media };
            prop_assert!(set.apply(&mut p).is_ok(), "rejected: {music:?}");
            prop_assert!(!too_many_at_once(&p, &p.music));
        }
    }
}
