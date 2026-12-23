//! Pure view logic for the music lane (#37,
//! docs/ux/decisions/song-editing.md): song blocks and crossfade marks on
//! the strip's x scale, the move and trim gestures with snapping, the
//! selection range and which songs a split cuts. No Slint here.

use std::collections::BTreeSet;

use clipforge_core::music::{
    self, SongEdge, SongId, music_end_of, placed_spans, song_length, song_spans_of, songs_at,
};
use clipforge_core::timeline::total_duration;
use clipforge_core::{Clip, FrameRate, Music, Project, Ticks};

use crate::editor_view::{ClipBox, x_at_time};
use crate::text_view::{LaneGesture, clip_edges, snap_dt};

/// One block on the music lane.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SongBlock {
    /// Index into `Music::songs`.
    pub song: usize,
    pub x: f32,
    pub width: f32,
    pub title: String,
    /// A repeat of a looped arrangement (dimmed, not selectable).
    pub repeat: bool,
    /// Width (px) of the crossfade at the block's start, which the title
    /// keeps clear of.
    pub lead: f32,
}

/// The music lane: song blocks as placed (also past the end of the show)
/// and their looped repeats, where songs crossfade, where they fade in and
/// out, where the show ends and the last song ends
/// (strip x).
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct MusicLane {
    pub blocks: Vec<SongBlock>,
    /// (x, width) of every overlap of two songs.
    pub crossfades: Vec<(f32, f32)>,
    /// Every song's own fades.
    pub fades: Vec<LaneFade>,
    pub show_end_x: f32,
    pub songs_end_x: f32,
}

/// A fade at one end of a song (strip x).
#[derive(Copy, Clone, Debug, PartialEq)]
pub(crate) struct LaneFade {
    pub x: f32,
    pub width: f32,
    /// Fade in, else fade out.
    pub rising: bool,
}

#[must_use]
pub(crate) fn music_lane(
    project: &Project,
    music: &Music,
    clips: &[Clip],
    boxes: &[ClipBox],
) -> MusicLane {
    if clips.is_empty() {
        return MusicLane::default();
    }
    let x = |t: Ticks| x_at_time(clips, boxes, t);
    let show_end = total_duration(clips);
    let title = |s: &music::SongSpan| {
        project
            .media_ref(s.media)
            .map(|m| m.name.clone())
            .unwrap_or_default()
    };
    let block = |s: &music::SongSpan| {
        let start = x(s.start);
        SongBlock {
            song: s.song,
            x: start,
            width: (x(s.end()) - start).max(1.0),
            title: title(s),
            repeat: s.pass > 0,
            lead: 0.0,
        }
    };
    let placed = placed_spans(project, music);
    let played = song_spans_of(project, music, show_end);
    let mut blocks: Vec<SongBlock> = placed.iter().map(block).collect();
    blocks.extend(played.iter().filter(|s| s.pass > 0).map(block));
    let mut crossfades = Vec::new();
    for (i, a) in placed.iter().enumerate() {
        for (j, b) in placed.iter().enumerate().skip(i + 1) {
            let (s, e) = (a.start.max(b.start), a.end().min(b.end()));
            if s < e {
                let width = (x(e) - x(s)).max(1.0);
                crossfades.push((x(s), width));
                // The later block starts inside the crossfade.
                blocks[j].lead = blocks[j].lead.max(width);
            }
        }
    }
    // The pieces of a split song share the fades of the whole: draw once.
    let ranges: BTreeSet<(Ticks, Ticks, bool)> = played
        .iter()
        .flat_map(|s| {
            let fade_in = s.edges.fade_in.map(|(a, b)| (a, b, true));
            fade_in
                .into_iter()
                .chain(s.edges.fade_out.map(|(a, b)| (a, b, false)))
        })
        .collect();
    let fades = ranges
        .into_iter()
        .map(|(a, b, rising)| LaneFade {
            x: x(a),
            width: x(b) - x(a),
            rising,
        })
        .collect();
    MusicLane {
        blocks,
        crossfades,
        fades,
        show_end_x: x(show_end),
        songs_end_x: x(music_end_of(project, music)),
    }
}

/// Timeline time at strip x: the strip is time × zoom, also past the end
/// of the show (where songs may sit).
#[must_use]
pub(crate) fn time_at_strip_x(x: f32, pps: f32) -> Ticks {
    if pps <= 0.0 {
        return Ticks::ZERO;
    }
    Ticks::from_seconds_f64(f64::from(x.max(0.0) / pps))
}

/// Whether strip-local `y` lies on the music lane.
#[must_use]
pub(crate) fn music_lane_at_y(y: f32, top: f32, height: f32) -> bool {
    height > 0.0 && y >= top && y < top + height
}

/// A move or trim of songs on the music lane, keyed by `SongId`.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SongDrag {
    pub gesture: LaneGesture,
    /// Strip x (px) at the press.
    pub press_x: f32,
    /// The dragged songs (only the pressed one for a trim).
    pub ids: Vec<SongId>,
    /// The music as it was at the press, and as shown now.
    pub original: Music,
    pub current: Music,
    /// The pointer moved past `editor_view::DRAG_THRESHOLD`.
    pub live: bool,
    /// A Cmd/Ctrl press on an already selected song: it leaves the
    /// selection on release if nothing moved (Finder behaviour).
    pub deselect_on_release: Option<SongId>,
}

impl SongDrag {
    #[must_use]
    pub(crate) fn new(music: &Music, ids: &[SongId], gesture: LaneGesture, press_x: f32) -> Self {
        SongDrag {
            gesture,
            press_x,
            ids: ids.to_vec(),
            original: music.clone(),
            current: music.clone(),
            live: false,
            deselect_on_release: None,
        }
    }

    /// The edges of the dragged songs in `music` that this gesture moves.
    fn edges(&self, project: &Project, music: &Music) -> Vec<Ticks> {
        music
            .songs
            .iter()
            .filter(|s| self.ids.contains(&s.id))
            .flat_map(|s| {
                let end = s.start + song_length(project, s);
                match self.gesture {
                    LaneGesture::Move => vec![s.start, end],
                    LaneGesture::Start => vec![s.start],
                    LaneGesture::End => vec![end],
                }
            })
            .collect()
    }

    /// One pointer move by `raw_dt` from the press: snaps to `targets`
    /// (when `snap`) or to whole frames, then lets the music rules clamp
    /// the result. Returns the target the songs now sit on, for the guide.
    pub(crate) fn step(
        &mut self,
        project: &Project,
        raw_dt: Ticks,
        targets: &[Ticks],
        pps: f32,
        rate: FrameRate,
        snap: bool,
    ) -> Option<Ticks> {
        let cands = self.edges(project, &self.original);
        let s = snap_dt(&cands, raw_dt, targets, pps, rate, snap);
        self.current = match (self.gesture, self.ids.first()) {
            (LaneGesture::Move, _) => music::move_songs(project, &self.original, &self.ids, s.dt),
            (LaneGesture::Start, Some(id)) => {
                music::trim_song(project, &self.original, *id, SongEdge::Start, s.dt)
            }
            (LaneGesture::End, Some(id)) => {
                music::trim_song(project, &self.original, *id, SongEdge::End, s.dt)
            }
            (_, None) => self.original.clone(),
        };
        s.edge
            .filter(|e| self.edges(project, &self.current).contains(e))
    }

    /// The song to take out of the selection on release: only when the
    /// press asked for it and the pointer never dragged.
    #[must_use]
    pub(crate) fn release_deselects(&self) -> Option<SongId> {
        self.deselect_on_release.filter(|_| !self.live)
    }
}

/// What a dragged song edge snaps to: clip edges, the playhead and the
/// edges of the songs that are not dragged.
#[must_use]
pub(crate) fn snap_targets(
    project: &Project,
    music: &Music,
    clips: &[Clip],
    playhead: Ticks,
    dragged: &[SongId],
) -> Vec<Ticks> {
    let mut out = clip_edges(clips);
    out.push(playhead);
    for s in music.songs.iter().filter(|s| !dragged.contains(&s.id)) {
        let len = song_length(project, s);
        if len > Ticks::ZERO {
            out.extend([s.start, s.start + len]);
        }
    }
    out.sort();
    out.dedup();
    out
}

/// The songs Cmd/Ctrl+B cuts at `at`: the selected songs there, else every
/// song there.
#[must_use]
pub(crate) fn split_targets(
    project: &Project,
    music: &Music,
    selection: &[SongId],
    at: Ticks,
) -> Vec<SongId> {
    let under = songs_at(project, music, at);
    let picked: Vec<SongId> = under
        .iter()
        .copied()
        .filter(|id| selection.contains(id))
        .collect();
    if picked.is_empty() { under } else { picked }
}

/// Songs from `from` to `to` (both included) in timeline order, for a
/// Shift-click range.
#[must_use]
pub(crate) fn time_range(
    project: &Project,
    music: &Music,
    from: SongId,
    to: SongId,
) -> Vec<SongId> {
    let order: Vec<SongId> = placed_spans(project, music)
        .iter()
        .map(|s| music.songs[s.song].id)
        .collect();
    let (Some(a), Some(b)) = (
        order.iter().position(|id| *id == from),
        order.iter().position(|id| *id == to),
    ) else {
        return vec![to];
    };
    order[a.min(b)..=a.max(b)].to_vec()
}

/// Indices into `Music::songs` in timeline order (start, then playlist
/// order), for the inspector list.
#[must_use]
pub(crate) fn timeline_order(music: &Music) -> Vec<usize> {
    let mut order: Vec<usize> = (0..music.songs.len()).collect();
    order.sort_by_key(|i| (music.songs[*i].start, *i));
    order
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor_view::layout;
    use clipforge_core::{Command, MediaId, MediaRef, RefKind};

    fn s(n: i64) -> Ticks {
        Ticks::from_seconds(n)
    }

    fn audio(secs: i64, name: &str) -> MediaRef {
        MediaRef {
            duration: Some(s(secs)),
            name: name.into(),
            ..MediaRef::new(MediaId::new(), RefKind::Audio, "/a")
        }
    }

    /// Photos of the given lengths and songs (length, name), back to back.
    fn project(photos: &[i64], songs: &[(i64, &str)]) -> Project {
        let mut p = Project::new();
        let photo = MediaRef::new(MediaId::new(), RefKind::Photo, "/p");
        Command::InsertClips {
            entries: photos
                .iter()
                .enumerate()
                .map(|(i, d)| (i, Clip::photo(photo.id, s(*d))))
                .collect(),
            media: vec![photo],
        }
        .apply(&mut p)
        .unwrap();
        let refs: Vec<MediaRef> = songs.iter().map(|(d, n)| audio(*d, n)).collect();
        let music = music::add_songs(&p, &Music::default(), &refs, None);
        Command::SetMusic { music, media: refs }
            .apply(&mut p)
            .unwrap();
        p
    }

    fn set_start(p: &mut Project, i: usize, start: i64) {
        let mut music = p.music.clone();
        music.songs[i].start = s(start);
        Command::SetMusic {
            music,
            media: vec![],
        }
        .apply(p)
        .unwrap();
    }

    #[test]
    fn song_blocks_follow_the_songs_and_mark_repeats() {
        let p = project(&[4, 4, 4, 4, 4], &[(7, "a.mp3"), (5, "b.mp3")]);
        let boxes = layout(&p.clips, 20.0);
        let lane = music_lane(&p, &p.music, &p.clips, &boxes);
        let summary: Vec<(usize, f32, f32, bool)> = lane
            .blocks
            .iter()
            .map(|b| (b.song, b.x, b.width, b.repeat))
            .collect();
        assert_eq!(
            summary,
            vec![
                (0, 0.0, 140.0, false),
                (1, 140.0, 100.0, false),
                (0, 240.0, 140.0, true),
                (1, 380.0, 20.0, true),
            ]
        );
        assert_eq!(lane.blocks[0].title, "a.mp3");
        // Every song fades out over its last 3 s; the last repeat is cut
        // to 1 s by the end of the show.
        let fades: Vec<(f32, f32, bool)> = lane
            .fades
            .iter()
            .map(|f| (f.x.round(), f.width.round(), f.rising))
            .collect();
        assert_eq!(
            fades,
            vec![
                (80.0, 60.0, false),
                (180.0, 60.0, false),
                (320.0, 60.0, false),
                (380.0, 20.0, false),
            ]
        );
        assert!(lane.crossfades.is_empty());
        assert!((lane.songs_end_x - 240.0).abs() < 1e-3);
    }

    #[test]
    fn overlaps_show_crossfades_and_songs_may_sit_past_the_end() {
        let mut p = project(&[4, 4], &[(6, "a"), (6, "b")]);
        p.music.looped = false;
        set_start(&mut p, 1, 4); // a 0..6, b 4..10; show ends at 8
        let boxes = layout(&p.clips, 10.0);
        let lane = music_lane(&p, &p.music, &p.clips, &boxes);
        assert_eq!(lane.crossfades, vec![(40.0, 20.0)]);
        assert_eq!((lane.blocks[0].lead, lane.blocks[1].lead), (0.0, 20.0));
        assert_eq!(lane.blocks[1].x, 40.0);
        assert!((lane.blocks[1].width - 60.0).abs() < 1e-3, "drawn whole");
        assert!((lane.show_end_x - 80.0).abs() < 1e-3);
        assert!((lane.songs_end_x - 100.0).abs() < 1e-3);
        let fades_end = lane.fades.iter().map(|f| f.x + f.width).fold(0.0, f32::max);
        assert!((fades_end - 80.0).abs() < 1e-3, "the show cuts the music");
    }

    #[test]
    fn song_blocks_are_empty_without_clips() {
        let p = project(&[4], &[]);
        assert!(
            music_lane(&p, &p.music, &p.clips, &layout(&p.clips, 10.0))
                .blocks
                .is_empty()
        );
        let p = project(&[], &[(7, "a.mp3")]);
        assert!(
            music_lane(&p, &p.music, &p.clips, &[]).blocks.is_empty(),
            "no clips, no show"
        );
    }

    #[test]
    fn a_move_snaps_to_a_clip_edge_and_stops_before_a_third_song() {
        let mut p = project(&[4, 4, 4, 4, 4], &[(6, "a"), (6, "b"), (3, "c")]);
        set_start(&mut p, 1, 4); // a 0..6, b 4..10
        set_start(&mut p, 2, 15); // c 15..18
        let c = p.music.songs[2].id;
        let rate = p.settings.frame_rate;
        let targets = snap_targets(&p, &p.music, &p.clips, s(13), &[c]);
        assert!(targets.contains(&s(13)) && targets.contains(&s(10)));
        let mut drag = SongDrag::new(&p.music, &[c], LaneGesture::Move, 0.0);
        // 3.1 s left at 40 px/s puts c's start 4 px from the clip edge at
        // 12 (8 px reach): it snaps there.
        let guide = drag.step(&p, Ticks::from_millis(-3_100), &targets, 40.0, rate, true);
        assert_eq!(guide, Some(s(12)));
        assert_eq!(drag.current.songs[2].start, s(12));
        // Without snapping: whole frames.
        drag.step(&p, Ticks::from_millis(-3_100), &targets, 40.0, rate, false);
        let frames = crate::editor_view::whole_frames(Ticks::from_millis(-3_100), rate);
        assert_eq!(drag.current.songs[2].start, s(15) + frames);
        // Far left (c's end would snap to b's start at 4): c stops at a's
        // end, 6 s, where a third song would join a and b; the guide only
        // shows on a target it really sits on.
        let guide = drag.step(&p, s(-14), &targets, 40.0, rate, true);
        assert_eq!(drag.current.songs[2].start, s(6));
        assert_eq!(guide, None);
    }

    #[test]
    fn a_trim_moves_one_edge_and_snaps_to_the_playhead() {
        let p = project(&[4, 4, 4], &[(10, "a")]);
        let a = p.music.songs[0].id;
        let targets = snap_targets(&p, &p.music, &p.clips, Ticks::from_millis(6_500), &[a]);
        let mut drag = SongDrag::new(&p.music, &[a], LaneGesture::End, 0.0);
        let guide = drag.step(
            &p,
            Ticks::from_millis(-3_450),
            &targets,
            40.0,
            p.settings.frame_rate,
            true,
        );
        assert_eq!(guide, Some(Ticks::from_millis(6_500)));
        assert_eq!(
            drag.current.songs[0].source_out,
            Some(Ticks::from_millis(6_500))
        );
        assert_eq!(drag.current.songs[0].start, Ticks::ZERO);
        let mut drag = SongDrag::new(&p.music, &[a], LaneGesture::Start, 0.0);
        drag.step(&p, s(2), &targets, 40.0, p.settings.frame_rate, false);
        assert_eq!(
            (drag.current.songs[0].start, drag.current.songs[0].source_in),
            (s(2), s(2))
        );
    }

    #[test]
    fn split_cuts_the_selected_songs_under_the_playhead_else_all() {
        let mut p = project(&[4, 4, 4], &[(6, "a"), (6, "b")]);
        set_start(&mut p, 1, 4);
        let (a, b) = (p.music.songs[0].id, p.music.songs[1].id);
        assert_eq!(split_targets(&p, &p.music, &[], s(5)), vec![a, b]);
        assert_eq!(split_targets(&p, &p.music, &[b], s(5)), vec![b]);
        assert_eq!(split_targets(&p, &p.music, &[b], s(2)), vec![a]);
        assert!(split_targets(&p, &p.music, &[], s(11)).is_empty());
    }

    #[test]
    fn shift_ranges_and_the_inspector_follow_timeline_order() {
        let mut p = project(&[4], &[(3, "a"), (3, "b"), (3, "c")]);
        set_start(&mut p, 0, 20); // b 3..6, c 6..9, a 20..23
        let ids: Vec<SongId> = p.music.songs.iter().map(|s| s.id).collect();
        assert_eq!(timeline_order(&p.music), vec![1, 2, 0]);
        assert_eq!(
            time_range(&p, &p.music, ids[1], ids[0]),
            vec![ids[1], ids[2], ids[0]]
        );
        assert_eq!(time_range(&p, &p.music, ids[2], ids[2]), vec![ids[2]]);
    }

    #[test]
    fn the_strip_maps_time_linearly_and_finds_the_lane() {
        assert_eq!(time_at_strip_x(80.0, 40.0), s(2));
        assert_eq!(time_at_strip_x(-5.0, 40.0), Ticks::ZERO);
        assert!(music_lane_at_y(200.0, 190.0, 40.0));
        assert!(!music_lane_at_y(230.0, 190.0, 40.0));
        assert!(!music_lane_at_y(180.0, 190.0, 40.0));
    }
}
