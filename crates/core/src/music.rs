//! Background music: songs placed on the music lane (ADR-0025). Each song
//! starts at its own time and plays a trimmed part of its file; gaps
//! between songs are silent, two overlapping songs crossfade, three never
//! play at once. Looping repeats the whole arrangement from the end of the
//! last song, and the end of the show always cuts the music.
//!
//! Everything here is derived from the project: where each song sits on the
//! timeline and how loud the music is at any instant (fades, crossfades and
//! ducking under video sound). The audio mixer in `export` and the preview
//! both read these functions so they agree. The pure editing helpers
//! (move, trim, split, add) keep the "at most two at once" rule.

use std::f64::consts::FRAC_PI_2;
use std::fmt;

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::ids::MediaId;
use crate::project::{ClipSource, MediaRef, Project};
use crate::time::Ticks;
use crate::timeline::placements;

/// Identity of a song in the playlist. Survives reordering and undo.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct SongId(Uuid);

impl SongId {
    #[must_use]
    pub fn new() -> Self {
        SongId(Uuid::new_v4())
    }
}

impl Default for SongId {
    fn default() -> Self {
        Self::new()
    }
}

impl fmt::Display for SongId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0.hyphenated())
    }
}

/// One song on the music lane: a file, where it starts on the timeline and
/// which part of the file plays.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Song {
    pub id: SongId,
    pub media: MediaId,
    /// Timeline time where the song starts. Files from before songs could
    /// move have no `start`; loading lays those songs back to back.
    #[serde(default)]
    pub start: Ticks,
    /// Position in the file where playback begins (the trimmed start).
    #[serde(default)]
    pub source_in: Ticks,
    /// Position in the file where playback stops (the trimmed end); `None`
    /// plays to the end of the file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_out: Option<Ticks>,
}

impl Song {
    /// The whole file, starting at the beginning of the show.
    #[must_use]
    pub fn new(media: MediaId) -> Song {
        Song::at(media, Ticks::ZERO)
    }

    /// The whole file, starting at `start`.
    #[must_use]
    pub fn at(media: MediaId, start: Ticks) -> Song {
        Song {
            id: SongId::new(),
            media,
            start,
            source_in: Ticks::ZERO,
            source_out: None,
        }
    }

    /// How long the song plays, given its file's duration (`None` when
    /// unknown): zero when the end is unknown.
    #[must_use]
    pub fn length(&self, duration: Option<Ticks>) -> Ticks {
        let end = match (self.source_out, duration) {
            (Some(o), Some(d)) => o.min(d),
            (Some(o), None) => o,
            (None, Some(d)) => d,
            (None, None) => return Ticks::ZERO,
        };
        end.saturating_sub(self.source_in).max(Ticks::ZERO)
    }
}

/// The project's music track.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Music {
    #[serde(default)]
    pub songs: Vec<Song>,
    /// Gain in percent (100 = unchanged, 0–200).
    #[serde(default = "default_volume")]
    pub volume_percent: u16,
    /// Fade in at the start of every song that does not crossfade in.
    #[serde(default)]
    pub fade_in: Ticks,
    /// Fade out before the end of every song that does not crossfade out,
    /// and before the end of the show.
    #[serde(default = "default_fade_out")]
    pub fade_out: Ticks,
    /// Repeat the songs from the end of the last one while the show lasts.
    #[serde(default = "yes")]
    pub looped: bool,
    /// Lower the music while a video clip plays its own sound, so video and
    /// music add up to the full level: a video at 20 % volume leaves 80 %
    /// music, a video at 100 % silences the music.
    #[serde(default = "yes")]
    pub duck: bool,
}

fn default_volume() -> u16 {
    100
}

fn default_fade_out() -> Ticks {
    Music::DEFAULT_FADE_OUT
}

fn yes() -> bool {
    true
}

impl Default for Music {
    fn default() -> Self {
        Music {
            songs: Vec::new(),
            volume_percent: 100,
            fade_in: Ticks::ZERO,
            fade_out: Music::DEFAULT_FADE_OUT,
            looped: true,
            duck: true,
        }
    }
}

impl Music {
    /// 100 %: louder than the source only clips it (user decision, 2026-09-29).
    pub const MAX_VOLUME: u16 = crate::project::MAX_VOLUME_PERCENT;
    pub const DEFAULT_FADE_OUT: Ticks = Ticks::from_seconds(3);
    /// Time the level takes to go down before and come back after a
    /// video's sound.
    pub const DUCK_RAMP: Ticks = Ticks::from_millis(500);
    /// Shortest a song can be trimmed to.
    pub const MIN_SONG_LENGTH: Ticks = Ticks::from_millis(200);

    #[must_use]
    pub fn gain(&self) -> f32 {
        f32::from(self.volume_percent.min(Self::MAX_VOLUME)) / 100.0
    }

    /// Index of the song with `id`.
    #[must_use]
    pub fn song_index(&self, id: SongId) -> Option<usize> {
        self.songs.iter().position(|s| s.id == id)
    }
}

/// An equal-power crossfade ramp of one song (timeline times): rising from
/// silence to full level, or falling from full level to silence.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct Crossfade {
    pub start: Ticks,
    pub end: Ticks,
    pub rising: bool,
}

/// The fades at the outer ends of a song: `None` where it crossfades with
/// another song (or the fade is off). A split song's pieces share the fades
/// of the whole.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct EdgeFades {
    /// Silent at the first time, full level at the second.
    pub fade_in: Option<(Ticks, Ticks)>,
    /// Full level at the first time, silent at the second.
    pub fade_out: Option<(Ticks, Ticks)>,
}

impl EdgeFades {
    /// The fades of a stretch of music playing `start..end`. Fades that do
    /// not fit share the stretch in proportion to their lengths.
    fn new(music: &Music, start: Ticks, end: Ticks, crossfades: &[Crossfade]) -> EdgeFades {
        let length = (end - start).max(Ticks::ZERO);
        let wanted = |on: bool, d: Ticks| if on { d.max(Ticks::ZERO) } else { Ticks::ZERO };
        let mut fade_in = wanted(
            !crossfades.iter().any(|f| f.rising && f.start == start),
            music.fade_in,
        );
        let mut fade_out = wanted(
            !crossfades.iter().any(|f| !f.rising && f.end == end),
            music.fade_out,
        );
        let both = fade_in.saturating_add(fade_out);
        if both > length {
            let share = fade_in.as_seconds_f64() / both.as_seconds_f64();
            fade_in = Ticks::from_seconds_f64(length.as_seconds_f64() * share).min(length);
            fade_out = length - fade_in;
        }
        EdgeFades {
            fade_in: (fade_in > Ticks::ZERO).then_some((start, start + fade_in)),
            fade_out: (fade_out > Ticks::ZERO).then_some((end - fade_out, end)),
        }
    }

    fn shifted(self, by: Ticks) -> EdgeFades {
        let shift = |f: Option<(Ticks, Ticks)>| f.map(|(a, b)| (a + by, b + by));
        EdgeFades {
            fade_in: shift(self.fade_in),
            fade_out: shift(self.fade_out),
        }
    }
}

/// Where one song plays on the timeline.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SongSpan {
    /// Index into `Music::songs`.
    pub song: usize,
    pub media: MediaId,
    /// Timeline start.
    pub start: Ticks,
    /// Position in the song file at `start`.
    pub source_start: Ticks,
    pub length: Ticks,
    /// 0 for the songs as placed, 1 and up for repeats of a looped
    /// arrangement.
    pub pass: u32,
    /// Crossfades with overlapping songs. Outside a ramp the song plays at
    /// full level.
    pub fades: Vec<Crossfade>,
    /// Fade in and out at the outer ends of the song.
    pub edges: EdgeFades,
    /// The unbroken stretch this span is part of (a split song counts as
    /// one), before the end of the show cuts it.
    run: (Ticks, Ticks),
}

impl SongSpan {
    #[must_use]
    pub fn end(&self) -> Ticks {
        self.start + self.length
    }

    /// Crossfade level at timeline time `t` (seconds): `sin` rising, `cos`
    /// falling, so two crossfading songs keep the same power.
    #[must_use]
    #[allow(clippy::cast_possible_truncation)]
    pub fn crossfade_at(&self, t: f64) -> f32 {
        let mut g = 1.0f64;
        for f in &self.fades {
            let (s, e) = (f.start.as_seconds_f64(), f.end.as_seconds_f64());
            if e <= s || t < s || t >= e {
                continue;
            }
            let u = (t - s) / (e - s) * FRAC_PI_2;
            g *= if f.rising { u.sin() } else { u.cos() };
        }
        g as f32
    }

    /// Whether the song always plays at full level (no fade of any kind).
    #[must_use]
    pub fn is_level(&self) -> bool {
        self.fades.is_empty() && self.edges == EdgeFades::default()
    }

    /// The song's own level at timeline time `t` (seconds): its crossfades
    /// times the linear fades at its outer ends.
    #[must_use]
    #[allow(clippy::cast_possible_truncation)]
    pub fn level_at(&self, t: f64) -> f32 {
        let mut g = 1.0f64;
        if let Some((s, e)) = self.edges.fade_in {
            let (s, e) = (s.as_seconds_f64(), e.as_seconds_f64());
            g *= ((t - s) / (e - s)).clamp(0.0, 1.0);
        }
        if let Some((s, e)) = self.edges.fade_out {
            let (s, e) = (s.as_seconds_f64(), e.as_seconds_f64());
            g *= ((e - t) / (e - s)).clamp(0.0, 1.0);
        }
        g as f32 * self.crossfade_at(t)
    }
}

/// Media durations for the song helpers: the project's media table plus
/// references that are about to be added.
#[derive(Copy, Clone)]
struct Durations<'a> {
    project: &'a Project,
    extra: &'a [MediaRef],
}

impl Durations<'_> {
    fn of(&self, media: MediaId) -> Option<Ticks> {
        self.extra
            .iter()
            .find(|r| r.id == media)
            .or_else(|| self.project.media_ref(media))
            .and_then(|m| m.duration)
            .map(|d| d.max(Ticks::ZERO))
    }

    fn length(&self, song: &Song) -> Ticks {
        song.length(self.of(song.media))
    }
}

fn durations(project: &Project) -> Durations<'_> {
    Durations {
        project,
        extra: &[],
    }
}

/// How long `song` plays (zero when its file's length is unknown).
#[must_use]
pub fn song_length(project: &Project, song: &Song) -> Ticks {
    durations(project).length(song)
}

/// Where the music ends: the end of the last song that plays, zero
/// without one. Gaps and trims count; loops do not.
#[must_use]
pub fn music_end(project: &Project) -> Ticks {
    music_end_of(project, &project.music)
}

/// [`music_end`] for `music` (for example a drag in progress).
#[must_use]
pub fn music_end_of(project: &Project, music: &Music) -> Ticks {
    end_of(durations(project), &music.songs)
}

fn end_of(d: Durations<'_>, songs: &[Song]) -> Ticks {
    songs
        .iter()
        .filter_map(|s| {
            let len = d.length(s);
            (len > Ticks::ZERO).then(|| s.start.saturating_add(len))
        })
        .max()
        .unwrap_or(Ticks::ZERO)
}

/// Songs that play: (index, start, length), ascending by start.
fn placed(d: Durations<'_>, music: &Music) -> Vec<(usize, Ticks, Ticks)> {
    let mut out: Vec<(usize, Ticks, Ticks)> = music
        .songs
        .iter()
        .enumerate()
        .filter_map(|(i, s)| {
            let len = d.length(s);
            (len > Ticks::ZERO).then_some((i, s.start, len))
        })
        .collect();
    out.sort_by_key(|(i, s, _)| (*s, *i));
    out
}

/// Whether three or more of the half-open intervals overlap somewhere.
#[must_use]
pub fn three_at_once(intervals: &[(Ticks, Ticks)]) -> bool {
    let mut events: Vec<(Ticks, i32)> = intervals
        .iter()
        .filter(|(s, e)| s < e)
        .flat_map(|(s, e)| [(*s, 1), (*e, -1)])
        .collect();
    // Ends before starts at the same instant: touching songs do not overlap.
    events.sort_unstable();
    let mut playing = 0;
    for (_, step) in events {
        playing += step;
        if playing > 2 {
            return true;
        }
    }
    false
}

fn intervals_of(d: Durations<'_>, music: &Music) -> Vec<(Ticks, Ticks)> {
    placed(d, music)
        .into_iter()
        .map(|(_, s, len)| (s, s.saturating_add(len)))
        .collect()
}

/// Whether three songs of `music` would play at once somewhere.
#[must_use]
pub fn too_many_at_once(project: &Project, music: &Music) -> bool {
    three_at_once(&intervals_of(durations(project), music))
}

/// A stretch of one file playing without a break: a song, or a song split
/// into pieces that still play on seamlessly. Crossfades belong to runs,
/// so splitting a song never changes what is heard.
struct Run {
    start: Ticks,
    end: Ticks,
    media: MediaId,
    source_end: Ticks,
    /// Indices into the placed list.
    members: Vec<usize>,
    fades: Vec<Crossfade>,
}

/// The run (start, end) of every placed song and its crossfade ramps (same
/// order as `placed`).
fn crossfades(
    music: &Music,
    placed: &[(usize, Ticks, Ticks)],
) -> Vec<((Ticks, Ticks), Vec<Crossfade>)> {
    let mut runs: Vec<Run> = Vec::new();
    for (k, &(i, start, len)) in placed.iter().enumerate() {
        let song = &music.songs[i];
        let end = start + len;
        if let Some(run) = runs
            .iter_mut()
            .find(|r| r.media == song.media && r.end == start && r.source_end == song.source_in)
        {
            run.end = end;
            run.source_end = song.source_in + len;
            run.members.push(k);
            continue;
        }
        runs.push(Run {
            start,
            end,
            media: song.media,
            source_end: song.source_in + len,
            members: vec![k],
            fades: Vec::new(),
        });
    }
    // The longer run first when two start together: it holds the other.
    runs.sort_by(|a, b| a.start.cmp(&b.start).then(b.end.cmp(&a.end)));
    let ramp = |start, end, rising| Crossfade { start, end, rising };
    for a in 0..runs.len() {
        for b in a + 1..runs.len() {
            let outer_end = runs[a].end;
            let (inner_start, inner_end) = (runs[b].start, runs[b].end);
            if inner_start >= outer_end {
                break;
            }
            if inner_end <= outer_end {
                // A song inside another: the music crosses over to it for
                // its first half and back for its second half.
                let mid = inner_start + (inner_end - inner_start) / 2;
                runs[a].fades.push(ramp(inner_start, mid, false));
                runs[a].fades.push(ramp(mid, inner_end, true));
                runs[b].fades.push(ramp(inner_start, mid, true));
                runs[b].fades.push(ramp(mid, inner_end, false));
            } else {
                runs[a].fades.push(ramp(inner_start, outer_end, false));
                runs[b].fades.push(ramp(inner_start, outer_end, true));
            }
        }
    }
    let mut out = vec![((Ticks::ZERO, Ticks::ZERO), Vec::new()); placed.len()];
    for run in runs {
        for k in run.members {
            out[k] = ((run.start, run.end), run.fades.clone());
        }
    }
    out
}

/// The songs of `music` as placed (one pass, not cut at the end of the
/// show), ascending by start, with their crossfades. The music lane draws
/// these.
#[must_use]
pub fn placed_spans(project: &Project, music: &Music) -> Vec<SongSpan> {
    let placed = placed(durations(project), music);
    let fades = crossfades(music, &placed);
    placed
        .iter()
        .zip(fades)
        .map(|(&(i, start, length), (run, fades))| SongSpan {
            song: i,
            media: music.songs[i].media,
            start,
            source_start: music.songs[i].source_in,
            length,
            pass: 0,
            edges: EdgeFades::new(music, run.0, run.1, &fades),
            fades,
            run,
        })
        .collect()
}

/// Most spans a looped arrangement repeats into (a runaway guard for very
/// short songs under a very long show).
const MAX_SPANS: usize = 100_000;

/// What plays until the show ends at `show_end`: the songs where they are
/// placed, then (when looping) the whole arrangement again and again from
/// the end of the last song. Everything is cut at `show_end`.
#[must_use]
pub fn song_spans(project: &Project, show_end: Ticks) -> Vec<SongSpan> {
    song_spans_of(project, &project.music, show_end)
}

/// [`song_spans`] for `music` (for example a drag in progress).
#[must_use]
pub fn song_spans_of(project: &Project, music: &Music, show_end: Ticks) -> Vec<SongSpan> {
    let placed = placed_spans(project, music);
    let mut out = Vec::new();
    let Some(first) = placed.first() else {
        return out;
    };
    let arrangement_start = first.start;
    let arrangement_end = placed
        .iter()
        .map(SongSpan::end)
        .max()
        .unwrap_or(first.start);
    let period = arrangement_end - arrangement_start;
    let mut pass: u32 = 0;
    loop {
        let offset = period * i64::from(pass);
        if arrangement_start + offset >= show_end || out.len() >= MAX_SPANS {
            break;
        }
        for s in &placed {
            let start = s.start + offset;
            if start >= show_end {
                continue;
            }
            // The end of the show cuts the song: it fades out there.
            let edges = if s.run.1 + offset > show_end {
                EdgeFades::new(music, s.run.0, show_end - offset, &s.fades)
            } else {
                s.edges
            };
            out.push(SongSpan {
                start,
                length: s.length.min(show_end - start),
                pass,
                edges: edges.shifted(offset),
                run: (s.run.0 + offset, s.run.1 + offset),
                fades: s
                    .fades
                    .iter()
                    .map(|f| Crossfade {
                        start: f.start + offset,
                        end: f.end + offset,
                        rising: f.rising,
                    })
                    .collect(),
                ..s.clone()
            });
        }
        if !music.looped || period <= Ticks::ZERO {
            break;
        }
        pass += 1;
    }
    out
}

/// The spans still (partly) ahead of `from`, with the first ones starting
/// at `from`. For starting playback in the middle of the show.
#[must_use]
pub fn song_spans_from(project: &Project, show_end: Ticks, from: Ticks) -> Vec<SongSpan> {
    song_spans(project, show_end)
        .into_iter()
        .filter(|s| s.end() > from)
        .map(|s| {
            if s.start >= from {
                s
            } else {
                let skip = from - s.start;
                SongSpan {
                    start: from,
                    source_start: s.source_start + skip,
                    length: s.length - skip,
                    ..s
                }
            }
        })
        .collect()
}

// ----- editing helpers (pure; the app wraps the result in `SetMusic`) -----

/// Which edge of a song a trim drags.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum SongEdge {
    Start,
    End,
}

/// (start, end) of every song in song order, zero-length songs included,
/// so two versions of the same music line up song by song.
fn intervals_by_song(d: Durations<'_>, music: &Music) -> Vec<(Ticks, Ticks)> {
    music
        .songs
        .iter()
        .map(|s| (s.start, s.start.saturating_add(d.length(s))))
        .collect()
}

/// The largest part of `requested` (walking from zero towards it) for which
/// `edit` keeps at most two songs playing at once: songs stop where a third
/// would join. Overlaps only change where a moving edge meets a still one,
/// so one test per stretch between those points is enough. Every moving
/// edge moves by exactly the delta.
fn walk(d: Durations<'_>, requested: Ticks, edit: impl Fn(Ticks) -> Music) -> Ticks {
    if requested == Ticks::ZERO {
        return requested;
    }
    let before = intervals_by_song(d, &edit(Ticks::ZERO));
    if three_at_once(&before) {
        // Already broken (a damaged file): do not get in the way.
        return requested;
    }
    let after = intervals_by_song(d, &edit(requested));
    let mut moving = Vec::new();
    let mut still = Vec::new();
    for ((s0, e0), (s1, e1)) in before.iter().zip(&after) {
        for (a, b) in [(s0, s1), (e0, e1)] {
            if a == b {
                still.push(*a);
            } else {
                moving.push(*a);
            }
        }
    }
    let forward = requested > Ticks::ZERO;
    let mut stops: Vec<Ticks> = moving
        .iter()
        .flat_map(|m| still.iter().map(move |s| *s - *m))
        .filter(|b| {
            if forward {
                *b > Ticks::ZERO && *b < requested
            } else {
                *b < Ticks::ZERO && *b > requested
            }
        })
        .collect();
    stops.push(requested);
    stops.sort_by_key(|b| b.flicks().abs());
    stops.dedup();
    let mut prev = Ticks::ZERO;
    for stop in stops {
        let mid = prev + (stop - prev) / 2;
        if three_at_once(&intervals_by_song(d, &edit(mid))) {
            return prev;
        }
        prev = stop;
    }
    requested
}

/// `music` with the songs `ids` moved by `delta`, as far as they can go:
/// no song starts before zero and no third song joins two that overlap.
#[must_use]
pub fn move_songs(project: &Project, music: &Music, ids: &[SongId], delta: Ticks) -> Music {
    let earliest = music
        .songs
        .iter()
        .filter(|s| ids.contains(&s.id))
        .map(|s| s.start)
        .min();
    let Some(earliest) = earliest else {
        return music.clone();
    };
    let delta = delta.max(Ticks::ZERO - earliest);
    let edit = |dt: Ticks| {
        let mut m = music.clone();
        for s in &mut m.songs {
            if ids.contains(&s.id) {
                s.start += dt;
            }
        }
        m
    };
    let delta = walk(durations(project), delta, edit);
    edit(delta)
}

/// `music` with one edge of song `id` dragged by `delta`, as far as it can
/// go: not beyond the file's own start or end, not shorter than
/// [`Music::MIN_SONG_LENGTH`], not before zero, and no third song at once.
#[must_use]
pub fn trim_song(
    project: &Project,
    music: &Music,
    id: SongId,
    edge: SongEdge,
    delta: Ticks,
) -> Music {
    let d = durations(project);
    let Some(i) = music.song_index(id) else {
        return music.clone();
    };
    let song = music.songs[i].clone();
    let len = d.length(&song);
    if len <= Ticks::ZERO {
        return music.clone();
    }
    let room = (len - Music::MIN_SONG_LENGTH).max(Ticks::ZERO);
    let delta = match edge {
        SongEdge::Start => {
            let lo = Ticks::ZERO - song.source_in.min(song.start);
            delta.clamp(lo.min(Ticks::ZERO), room)
        }
        SongEdge::End => {
            let hi = d.of(song.media).map_or(Ticks::ZERO, |dur| {
                (dur - song.source_in - len).max(Ticks::ZERO)
            });
            delta.clamp(Ticks::ZERO - room, hi)
        }
    };
    let edit = |dt: Ticks| {
        let mut m = music.clone();
        let s = &mut m.songs[i];
        match edge {
            SongEdge::Start => {
                s.start += dt;
                s.source_in += dt;
            }
            SongEdge::End => s.source_out = Some(song.source_in + len + dt),
        }
        m
    };
    let delta = walk(d, delta, edit);
    if delta == Ticks::ZERO {
        return music.clone();
    }
    edit(delta)
}

/// `music` with every song of `ids` that plays across `at` cut there into
/// two songs that play on seamlessly. `None` when no song was cut.
#[must_use]
pub fn split_songs(project: &Project, music: &Music, ids: &[SongId], at: Ticks) -> Option<Music> {
    let d = durations(project);
    let mut out = music.clone();
    out.songs.clear();
    let mut cut = false;
    for song in &music.songs {
        let len = d.length(song);
        if !ids.contains(&song.id) || at <= song.start || at >= song.start + len {
            out.songs.push(song.clone());
            continue;
        }
        let point = song.source_in + (at - song.start);
        out.songs.push(Song {
            source_out: Some(point),
            ..song.clone()
        });
        out.songs.push(Song {
            id: SongId::new(),
            start: at,
            source_in: point,
            ..song.clone()
        });
        cut = true;
    }
    cut.then_some(out)
}

/// Ids of the songs of `music` that play across `at` (not just touching it).
#[must_use]
pub fn songs_at(project: &Project, music: &Music, at: Ticks) -> Vec<SongId> {
    let d = durations(project);
    music
        .songs
        .iter()
        .filter(|s| s.start < at && at < s.start.saturating_add(d.length(s)))
        .map(|s| s.id)
        .collect()
}

/// `music` with a song for each of `refs`, back to back from `at`; after
/// the last song when `at` is `None` or when songs placed there would make
/// three play at once.
#[must_use]
pub fn add_songs(project: &Project, music: &Music, refs: &[MediaRef], at: Option<Ticks>) -> Music {
    let d = Durations {
        project,
        extra: refs,
    };
    let place = |from: Ticks| {
        let mut m = music.clone();
        let mut cursor = from;
        for r in refs {
            let mut song = Song::at(r.id, cursor);
            // A known length is pinned, so a file that grows later cannot
            // push the song into the next ones; an unknown one still takes
            // its own place, so songs added together never stack.
            song.source_out = d.of(r.id).filter(|len| *len > Ticks::ZERO);
            let len = d.length(&song).max(Music::MIN_SONG_LENGTH);
            cursor = cursor.saturating_add(len);
            m.songs.push(song);
        }
        m
    };
    if let Some(at) = at {
        let m = place(at.max(Ticks::ZERO));
        if !three_at_once(&intervals_of(d, &m)) {
            return m;
        }
    }
    place(end_of(d, &music.songs))
}

/// Songs of a file from before songs could move (`unplaced` indices) get
/// the times they played at: back to back from zero, in playlist order.
pub(crate) fn place_back_to_back(project: &mut Project, unplaced: &[usize]) {
    let lengths: Vec<Ticks> = project
        .music
        .songs
        .iter()
        .map(|s| song_length(project, s).min(Ticks::MAX_SPAN))
        .collect();
    let mut cursor = Ticks::ZERO;
    for (i, song) in project.music.songs.iter_mut().enumerate() {
        if unplaced.contains(&i) {
            song.start = cursor.min(Ticks::MAX_SPAN);
            cursor = cursor.saturating_add(lengths[i]);
        }
    }
}

/// Makes music that files changed under (or an old version wrote) valid
/// again: trims end with their file ([`clamp_trims`]) and songs that would
/// make a third play at once move back to back after the others
/// ([`unstacked`]). Returns whether the music changed.
pub(crate) fn repair(project: &mut Project) -> bool {
    let before = project.music.clone();
    clamp_trims(project);
    if let Some(m) = unstacked(project, &project.music) {
        project.music = m;
    }
    project.music != before
}

/// `music` with every song that would make a third play at once moved
/// back to back after the end of the others (in their order); `None` when
/// no three play at once.
#[must_use]
pub fn unstacked(project: &Project, music: &Music) -> Option<Music> {
    let d = durations(project);
    let mut kept: Vec<(Ticks, Ticks)> = Vec::new();
    let mut moved = Vec::new();
    for (i, start, len) in placed(d, music) {
        kept.push((start, start.saturating_add(len)));
        if three_at_once(&kept) {
            kept.pop();
            moved.push((i, len));
        }
    }
    if moved.is_empty() {
        return None;
    }
    let mut m = music.clone();
    let mut cursor = kept.iter().map(|k| k.1).max().unwrap_or(Ticks::ZERO);
    for (i, len) in moved {
        m.songs[i].start = cursor.min(Ticks::MAX_SPAN);
        cursor = cursor.saturating_add(len);
    }
    Some(m)
}

/// Trims that reach past the end of a file (it was replaced by a shorter
/// one) end with the file, so the project still opens.
fn clamp_trims(project: &mut Project) {
    let ends: Vec<Option<Ticks>> = project
        .music
        .songs
        .iter()
        .map(|s| durations(project).of(s.media))
        .collect();
    for (song, end) in project.music.songs.iter_mut().zip(ends) {
        let Some(end) = end else { continue };
        if song.source_out.is_some_and(|o| o > end) {
            song.source_out = Some(end);
        }
        if song.source_in > Ticks::ZERO && song.source_in >= end {
            song.source_in = Ticks::ZERO;
            song.source_out = None;
        }
    }
}

/// Music level over time: volume and ducking. Built once per mix; `gain_at`
/// is cheap enough to call every few samples. Fades and crossfades are per
/// song ([`SongSpan::level_at`]) and multiply this.
#[derive(Clone, Debug, PartialEq)]
pub struct MusicEnvelope {
    volume: f32,
    /// When the music starts and stops (seconds).
    music_start: f64,
    music_end: f64,
    /// Where video clips play sound (seconds) and at what gain; empty when
    /// ducking is off.
    ducked: Vec<SoundInterval>,
    duck_ramp: f64,
}

impl MusicEnvelope {
    #[must_use]
    pub fn new(project: &Project, show_end: Ticks) -> MusicEnvelope {
        let music = &project.music;
        let spans = song_spans(project, show_end);
        let music_start = spans.first().map_or(Ticks::ZERO, |s| s.start);
        let music_end = spans.iter().map(SongSpan::end).max().unwrap_or(Ticks::ZERO);
        let ducked = if music.duck {
            sound_intervals(project)
        } else {
            Vec::new()
        };
        MusicEnvelope {
            volume: music.gain(),
            music_start: music_start.as_seconds_f64(),
            music_end: music_end.as_seconds_f64(),
            ducked,
            duck_ramp: Music::DUCK_RAMP.as_seconds_f64(),
        }
    }

    /// Linear gain at timeline time `t` (seconds), the songs' own fades aside.
    #[must_use]
    #[allow(clippy::cast_possible_truncation)]
    pub fn gain_at(&self, t: f64) -> f32 {
        if t < 0.0 || t < self.music_start || t >= self.music_end {
            return 0.0;
        }
        let mut g = f64::from(self.volume);
        g *= self.duck_factor(t);
        g as f32
    }

    /// Music share left over by the video sound at `t`: `1 - video gain`
    /// (capped at 100 %), eased in and out over the ramp around each clip.
    /// Overlapping clips (a dissolve) count with the louder one.
    fn duck_factor(&self, t: f64) -> f64 {
        let mut taken: f64 = 0.0;
        for iv in &self.ducked {
            if iv.start > t + self.duck_ramp {
                break;
            }
            // 1 inside the clip, falling linearly to 0 over the ramp.
            let closeness = if t >= iv.start && t < iv.end {
                1.0
            } else if t < iv.start {
                1.0 - (iv.start - t) / self.duck_ramp
            } else {
                1.0 - (t - iv.end) / self.duck_ramp
            };
            taken = taken.max(closeness.clamp(0.0, 1.0) * f64::from(iv.gain.min(1.0)));
        }
        1.0 - taken
    }
}

/// Where a video clip plays sound on the timeline (seconds) and how loud.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct SoundInterval {
    pub start: f64,
    pub end: f64,
    /// The clip's linear gain (1 = 100 %).
    pub gain: f32,
}

/// Every video clip that plays sound, ascending by start.
#[must_use]
pub fn sound_intervals(project: &Project) -> Vec<SoundInterval> {
    let places = placements(&project.clips);
    let mut spans: Vec<SoundInterval> = project
        .clips
        .iter()
        .zip(&places)
        .filter(|(c, _)| matches!(c.source, ClipSource::Video { .. }) && c.gain() > 0.0)
        .map(|(c, p)| SoundInterval {
            start: p.start.as_seconds_f64(),
            end: p.end.as_seconds_f64(),
            gain: c.gain(),
        })
        .collect();
    spans.sort_by(|a, b| a.start.total_cmp(&b.start));
    spans
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command::Command;
    use crate::project::{Clip, MediaRef, RefKind};

    fn media(kind: RefKind, secs: Option<i64>) -> MediaRef {
        MediaRef {
            duration: secs.map(Ticks::from_seconds),
            ..MediaRef::new(MediaId::new(), kind, "/m")
        }
    }

    /// A show of `photos` four-second photos with songs of the given
    /// lengths.
    fn show(photos: usize, songs: &[i64]) -> Project {
        let mut p = Project::new();
        let photo = media(RefKind::Photo, None);
        Command::InsertClips {
            entries: (0..photos)
                .map(|i| (i, Clip::photo(photo.id, Ticks::from_seconds(4))))
                .collect(),
            media: vec![photo],
        }
        .apply(&mut p)
        .unwrap();
        let refs: Vec<MediaRef> = songs
            .iter()
            .map(|s| media(RefKind::Audio, Some(*s)))
            .collect();
        let music = add_songs(&p, &Music::default(), &refs, None);
        Command::SetMusic { music, media: refs }
            .apply(&mut p)
            .unwrap();
        p
    }

    /// Sets song `i` to start at `start` and play `from..to` of its file
    /// (seconds; `to` `None` = to the end).
    fn place(p: &mut Project, i: usize, start: i64, from: i64, to: Option<i64>) {
        let mut music = p.music.clone();
        let s = &mut music.songs[i];
        s.start = Ticks::from_seconds(start);
        s.source_in = Ticks::from_seconds(from);
        s.source_out = to.map(Ticks::from_seconds);
        Command::SetMusic {
            music,
            media: vec![],
        }
        .apply(p)
        .unwrap();
    }

    fn summary(spans: &[SongSpan]) -> Vec<(usize, i64, i64, i64, u32)> {
        spans
            .iter()
            .map(|s| {
                (
                    s.song,
                    secs(s.start),
                    secs(s.length),
                    secs(s.source_start),
                    s.pass,
                )
            })
            .collect()
    }

    fn secs(t: Ticks) -> i64 {
        t.flicks() / crate::time::FLICKS_PER_SECOND
    }

    #[test]
    fn songs_play_back_to_back_and_stop_with_the_show() {
        let p = show(5, &[7, 5]); // show 20 s, playlist 12 s, looped
        let spans = song_spans(&p, Ticks::from_seconds(20));
        let summary: Vec<(usize, i64, i64)> = spans
            .iter()
            .map(|s| (s.song, secs(s.start), secs(s.length)))
            .collect();
        assert_eq!(summary, vec![(0, 0, 7), (1, 7, 5), (0, 12, 7), (1, 19, 1)]);
        assert_eq!(music_end(&p), Ticks::from_seconds(12));
    }

    #[test]
    fn without_loop_the_playlist_plays_once() {
        let mut p = show(5, &[7, 5]);
        p.music.looped = false;
        let spans = song_spans(&p, Ticks::from_seconds(20));
        assert_eq!(spans.len(), 2);
        assert_eq!(spans[1].end(), Ticks::from_seconds(12));
        // A long song is cut at the end of the show.
        let p = show(1, &[60]);
        let spans = song_spans(&p, Ticks::from_seconds(4));
        assert_eq!(spans.len(), 1);
        assert_eq!(spans[0].length, Ticks::from_seconds(4));
    }

    #[test]
    fn unknown_durations_are_skipped_and_never_loop_forever() {
        let mut p = show(2, &[]);
        let silent = media(RefKind::Audio, None);
        let mut music = Music::default();
        music.songs.push(Song::new(silent.id));
        Command::SetMusic {
            music,
            media: vec![silent],
        }
        .apply(&mut p)
        .unwrap();
        assert!(song_spans(&p, Ticks::from_seconds(8)).is_empty());
        assert_eq!(music_end(&p), Ticks::ZERO);
    }

    #[test]
    fn spans_from_the_middle_start_inside_a_song() {
        let p = show(5, &[7, 5]);
        let spans = song_spans_from(&p, Ticks::from_seconds(20), Ticks::from_seconds(9));
        assert_eq!(spans[0].song, 1);
        assert_eq!(spans[0].start, Ticks::from_seconds(9));
        assert_eq!(spans[0].source_start, Ticks::from_seconds(2));
        assert_eq!(spans[0].length, Ticks::from_seconds(3));
        assert_eq!(spans.len(), 3);
    }

    /// Level of the music at `t` seconds of a show of `secs` seconds: every
    /// song that plays then, times the envelope.
    fn level(p: &Project, secs: i64, t: f64) -> f32 {
        let end = Ticks::from_seconds(secs);
        let songs: f32 = song_spans(p, end)
            .iter()
            .filter(|s| t >= s.start.as_seconds_f64() && t < s.end().as_seconds_f64())
            .map(|s| s.level_at(t))
            .sum();
        songs * MusicEnvelope::new(p, end).gain_at(t)
    }

    #[test]
    fn music_fades_in_and_out_at_the_ends_of_the_show() {
        let mut p = show(5, &[60]); // music plays 0..20 s
        p.music.fade_in = Ticks::from_seconds(2);
        p.music.fade_out = Ticks::from_seconds(4);
        p.music.volume_percent = 50;
        for (t, want) in [(0.0, 0.0), (1.0, 0.25), (10.0, 0.5), (18.0, 0.25)] {
            assert!((level(&p, 20, t) - want).abs() < 1e-6, "{t} s");
        }
        let env = MusicEnvelope::new(&p, Ticks::from_seconds(20));
        assert!(env.gain_at(20.0).abs() < 1e-6);
        assert!(env.gain_at(-1.0).abs() < 1e-6);
    }

    #[test]
    fn every_song_fades_in_and_out_at_its_own_ends() {
        // 0..10 s, a gap, 15..25 s, touching 25..35 s; the show lasts 40 s.
        let mut p = show(10, &[10, 10, 10]);
        place(&mut p, 1, 15, 0, None);
        place(&mut p, 2, 25, 0, None);
        p.music.looped = false;
        p.music.fade_in = Ticks::from_seconds(2);
        p.music.fade_out = Ticks::from_seconds(4);
        for start in [0.0, 15.0, 25.0] {
            for (t, want) in [(0.0, 0.0), (1.0, 0.5), (3.0, 1.0), (8.0, 0.5), (9.0, 0.25)] {
                let got = level(&p, 40, start + t);
                assert!((got - want).abs() < 1e-6, "{} s: {got}", start + t);
            }
        }
        // Repeats of a looped arrangement fade like the songs themselves.
        let mut p = show(5, &[10]);
        p.music.fade_out = Ticks::from_seconds(4);
        assert!((level(&p, 20, 8.0) - 0.5).abs() < 1e-6);
        assert!((level(&p, 20, 18.0) - 0.5).abs() < 1e-6);
    }

    #[test]
    fn a_crossfade_replaces_the_fades_where_songs_overlap() {
        let mut p = show(5, &[10, 10]);
        place(&mut p, 1, 8, 0, None); // 0..10 and 8..18 s
        p.music.looped = false;
        p.music.fade_in = Ticks::from_seconds(2);
        p.music.fade_out = Ticks::from_seconds(4);
        let spans = song_spans(&p, Ticks::from_seconds(20));
        let s = Ticks::from_seconds;
        assert_eq!(spans[0].edges.fade_in, Some((s(0), s(2))));
        assert_eq!(spans[0].edges.fade_out, None);
        assert_eq!(spans[1].edges.fade_in, None);
        assert_eq!(spans[1].edges.fade_out, Some((s(14), s(18))));
        // The show ends inside the crossfade: both songs fade out there.
        let spans = song_spans(&p, s(9));
        for span in &spans {
            let end = span.edges.fade_out.map(|(_, e)| e);
            assert_eq!(end, Some(s(9)));
        }
    }

    #[test]
    fn a_split_song_fades_only_at_its_outer_ends() {
        let mut p = show(5, &[10]);
        p.music.looped = false;
        p.music.fade_in = Ticks::from_seconds(2);
        let id = p.music.songs[0].id;
        let whole: Vec<f32> = (0..20).map(|k| level(&p, 20, f64::from(k) * 0.5)).collect();
        // Cut inside the fade-out and in the middle.
        for at in [5, 8] {
            let mut q = p.clone();
            q.music = split_songs(&q, &q.music, &[id], Ticks::from_seconds(at)).unwrap();
            assert_eq!(q.music.songs.len(), 2);
            let split: Vec<f32> = (0..20).map(|k| level(&q, 20, f64::from(k) * 0.5)).collect();
            assert_eq!(whole, split, "cut at {at} s");
        }
    }

    #[test]
    fn fades_longer_than_the_song_share_it() {
        let mut p = show(5, &[3]);
        p.music.looped = false;
        p.music.fade_in = Ticks::from_seconds(4);
        p.music.fade_out = Ticks::from_seconds(8);
        assert!((level(&p, 20, 0.5) - 0.5).abs() < 1e-6);
        assert!((level(&p, 20, 1.0) - 1.0).abs() < 1e-6);
        assert!((level(&p, 20, 2.0) - 0.5).abs() < 1e-6);
    }

    #[test]
    fn music_makes_room_for_the_video_sound() {
        let mut p = show(2, &[60]); // photos 0..8 s
        let video = media(RefKind::Video, Some(4));
        Command::InsertClips {
            entries: vec![(1, Clip::video(video.id, Ticks::from_seconds(4)))],
            media: vec![video],
        }
        .apply(&mut p)
        .unwrap(); // photo 0..4, video 4..8, photo 8..12
        p.music.fade_out = Ticks::ZERO;
        let at = |p: &Project, t: f64| MusicEnvelope::new(p, Ticks::from_seconds(12)).gain_at(t);
        // Video at 100 %: only the video is heard.
        assert!((at(&p, 2.0) - 1.0).abs() < 1e-6);
        assert!(at(&p, 6.0).abs() < 1e-6);
        assert!((at(&p, 3.75) - 0.5).abs() < 1e-3, "ramp down");
        assert!((at(&p, 8.25) - 0.5).abs() < 1e-3, "ramp up");
        assert!((at(&p, 10.0) - 1.0).abs() < 1e-6);
        // 50 % video → 50 % music; 20 % → 80 %; louder than 100 % → silent.
        for (volume, music) in [(50, 0.5), (20, 0.8), (150, 0.0)] {
            p.clips[1].volume_percent = volume;
            assert!((at(&p, 6.0) - music).abs() < 1e-6, "{volume} %");
        }
        // The music volume setting still scales what is left.
        p.clips[1].volume_percent = 50;
        p.music.volume_percent = 50;
        assert!((at(&p, 6.0) - 0.25).abs() < 1e-6);
        // Off, or a muted video: no ducking.
        p.music.volume_percent = 100;
        p.music.duck = false;
        assert!((at(&p, 6.0) - 1.0).abs() < 1e-6);
        p.music.duck = true;
        p.clips[1].muted = true;
        assert!((at(&p, 6.0) - 1.0).abs() < 1e-6);
    }

    #[test]
    fn overlapping_clips_duck_by_the_louder_one() {
        let mut p = Project::new();
        let v = media(RefKind::Video, Some(4));
        let mut b = Clip::video(v.id, Ticks::from_seconds(4));
        b.volume_percent = 40;
        b.transition_in = crate::project::Transition {
            kind: crate::project::TransitionKind::CrossDissolve,
            duration: Ticks::SECOND,
        };
        let mut a = Clip::video(v.id, Ticks::from_seconds(4));
        a.volume_percent = 70;
        Command::InsertClips {
            entries: vec![(0, a), (1, b)],
            media: vec![v],
        }
        .apply(&mut p)
        .unwrap(); // a 0..4, b 3..7
        let iv = sound_intervals(&p);
        assert_eq!(iv.len(), 2);
        assert!((iv[1].start - 3.0).abs() < 1e-9 && (iv[1].gain - 0.4).abs() < 1e-6);
        let refs: Vec<MediaRef> = vec![media(RefKind::Audio, Some(60))];
        let music = Music {
            songs: vec![Song::new(refs[0].id)],
            fade_out: Ticks::ZERO,
            ..Music::default()
        };
        Command::SetMusic { music, media: refs }
            .apply(&mut p)
            .unwrap();
        let env = MusicEnvelope::new(&p, Ticks::from_seconds(7));
        assert!(
            (env.gain_at(3.5) - 0.3).abs() < 1e-6,
            "70 % clip wins in the overlap"
        );
        assert!((env.gain_at(5.0) - 0.6).abs() < 1e-6);
    }

    #[test]
    fn placed_songs_leave_silent_gaps_and_loop_from_the_last_end() {
        let mut p = show(5, &[3, 4]); // show 20 s
        place(&mut p, 0, 2, 0, None); // 2..5
        place(&mut p, 1, 7, 1, Some(3)); // 7..9, file 1..3
        assert_eq!(music_end(&p), Ticks::from_seconds(9));
        let spans = song_spans(&p, Ticks::from_seconds(20));
        // The arrangement 2..9 repeats from 9: 9..12, 14..16, 16..19; the
        // next pass would start past the end.
        assert_eq!(
            summary(&spans),
            vec![
                (0, 2, 3, 0, 0),
                (1, 7, 2, 1, 0),
                (0, 9, 3, 0, 1),
                (1, 14, 2, 1, 1),
                (0, 16, 3, 0, 2),
            ]
        );
        let env = MusicEnvelope::new(&p, Ticks::from_seconds(20));
        assert!(
            env.gain_at(1.0).abs() < 1e-6,
            "silent before the first song"
        );
        p.music.looped = false;
        assert_eq!(song_spans(&p, Ticks::from_seconds(20)).len(), 2);
    }

    #[test]
    fn the_fade_in_starts_with_the_first_song() {
        let mut p = show(5, &[10]);
        place(&mut p, 0, 4, 0, None);
        p.music.fade_in = Ticks::from_seconds(2);
        assert!(level(&p, 20, 4.0).abs() < 1e-6);
        assert!((level(&p, 20, 5.0) - 0.5).abs() < 1e-6);
        assert!((level(&p, 20, 7.0) - 1.0).abs() < 1e-6);
    }

    #[test]
    fn overlapping_songs_crossfade_with_equal_power() {
        let mut p = show(5, &[6, 6]);
        place(&mut p, 1, 4, 0, None); // a 0..6, b 4..10
        let spans = placed_spans(&p, &p.music);
        let (a, b) = (&spans[0], &spans[1]);
        let half = std::f32::consts::FRAC_1_SQRT_2;
        assert!((a.crossfade_at(3.0) - 1.0).abs() < 1e-6);
        assert!((a.crossfade_at(5.0) - half).abs() < 1e-6);
        assert!((b.crossfade_at(5.0) - half).abs() < 1e-6);
        for t in [4.0, 4.3, 4.9, 5.5, 5.99] {
            let power = a.crossfade_at(t).powi(2) + b.crossfade_at(t).powi(2);
            assert!((power - 1.0).abs() < 1e-5, "{t}: {power}");
        }
        assert!(b.crossfade_at(4.0).abs() < 1e-6);
        assert!((b.crossfade_at(7.0) - 1.0).abs() < 1e-6);
    }

    #[test]
    fn a_song_inside_another_crosses_over_and_back() {
        let mut p = show(5, &[10, 4]);
        place(&mut p, 1, 3, 0, None); // a 0..10, b 3..7
        let spans = placed_spans(&p, &p.music);
        let (a, b) = (&spans[0], &spans[1]);
        assert!(a.crossfade_at(5.0).abs() < 1e-6);
        assert!((b.crossfade_at(5.0) - 1.0).abs() < 1e-6);
        assert!((a.crossfade_at(8.0) - 1.0).abs() < 1e-6);
        let power = a.crossfade_at(6.0).powi(2) + b.crossfade_at(6.0).powi(2);
        assert!((power - 1.0).abs() < 1e-5);
    }

    #[test]
    fn three_songs_at_once_are_rejected() {
        let mut p = show(5, &[6, 6, 6]);
        let mut music = p.music.clone();
        for s in &mut music.songs {
            s.start = Ticks::ZERO;
        }
        assert!(too_many_at_once(&p, &music));
        let set = Command::SetMusic {
            music,
            media: vec![],
        };
        assert!(set.apply(&mut p).is_err());
        // Touching songs do not overlap.
        assert!(!three_at_once(&[
            (Ticks::ZERO, Ticks::SECOND),
            (Ticks::SECOND, Ticks::from_seconds(2)),
            (Ticks::ZERO, Ticks::from_seconds(2)),
        ]));
    }

    #[test]
    fn trims_must_stay_inside_the_file() {
        let mut p = show(1, &[6]);
        for (from, to) in [(6, None), (0, Some(7)), (3, Some(3))] {
            let mut music = p.music.clone();
            music.songs[0].source_in = Ticks::from_seconds(from);
            music.songs[0].source_out = to.map(Ticks::from_seconds);
            let set = Command::SetMusic {
                music,
                media: vec![],
            };
            assert!(set.apply(&mut p).is_err(), "{from} {to:?}");
        }
    }

    #[test]
    fn a_moved_song_stops_where_a_third_would_join() {
        let mut p = show(5, &[6, 6, 5]);
        place(&mut p, 1, 4, 0, None); // a 0..6, b 4..10
        place(&mut p, 2, 20, 0, None); // c 20..25
        let [a, b, c] = [0, 1, 2].map(|i| p.music.songs[i].id);
        let m = move_songs(&p, &p.music, &[c], Ticks::from_seconds(-18));
        assert_eq!(m.songs[2].start, Ticks::from_seconds(6), "stops at a's end");
        // Freely into the gap, and never before zero.
        let m = move_songs(&p, &p.music, &[c], Ticks::from_seconds(-8));
        assert_eq!(m.songs[2].start, Ticks::from_seconds(12));
        let m = move_songs(&p, &p.music, &[a], Ticks::from_seconds(-3));
        assert_eq!(m.songs[0].start, Ticks::ZERO);
        // Two songs move together and stop before they would take c in.
        let m = move_songs(&p, &p.music, &[a, b], Ticks::from_seconds(30));
        assert_eq!(
            (m.songs[0].start, m.songs[1].start),
            (Ticks::from_seconds(14), Ticks::from_seconds(18))
        );
    }

    #[test]
    fn trims_stop_at_the_file_ends_the_minimum_and_a_third_song() {
        let mut p = show(5, &[6, 6]);
        place(&mut p, 1, 10, 2, Some(5)); // b 10..13, file 2..5 of 6
        let b = p.music.songs[1].id;
        let start = |m: &Music| (secs(m.songs[1].start), secs(m.songs[1].source_in));
        let m = trim_song(&p, &p.music, b, SongEdge::Start, Ticks::from_seconds(-5));
        assert_eq!(start(&m), (8, 0), "not before the file's start");
        let m = trim_song(&p, &p.music, b, SongEdge::Start, Ticks::from_seconds(1));
        assert_eq!(start(&m), (11, 3));
        let m = trim_song(&p, &p.music, b, SongEdge::End, Ticks::from_seconds(5));
        assert_eq!(m.songs[1].source_out, Some(Ticks::from_seconds(6)));
        let m = trim_song(&p, &p.music, b, SongEdge::End, Ticks::from_seconds(-5));
        assert_eq!(
            m.songs[1].source_out,
            Some(Ticks::from_seconds(2) + Music::MIN_SONG_LENGTH)
        );
        // With c at 5..9, b may overlap c alone.
        let mut p = show(5, &[6, 6, 4]);
        place(&mut p, 1, 10, 2, Some(5));
        place(&mut p, 2, 5, 0, None);
        let b = p.music.songs[1].id;
        let m = trim_song(&p, &p.music, b, SongEdge::Start, Ticks::from_seconds(-1));
        assert_eq!(start(&m), (9, 1));
        let m = trim_song(&p, &p.music, b, SongEdge::Start, Ticks::from_seconds(-2));
        assert_eq!(start(&m), (8, 0));
        let mut p = show(5, &[6, 6, 4]);
        place(&mut p, 1, 10, 5, None); // b 10..11, file 5..6
        place(&mut p, 2, 4, 0, None); // c 4..8
        let b = p.music.songs[1].id;
        let m = trim_song(&p, &p.music, b, SongEdge::Start, Ticks::from_seconds(-5));
        assert_eq!(start(&m), (6, 1), "stops at a's end");
    }

    #[test]
    fn a_split_song_plays_on_seamlessly() {
        let mut p = show(5, &[6, 6]);
        place(&mut p, 1, 4, 0, None); // a 0..6, b 4..10
        let before = song_spans(&p, Ticks::from_seconds(20));
        let a = p.music.songs[0].id;
        let at = Ticks::from_millis(4_500); // inside the crossfade
        assert_eq!(songs_at(&p, &p.music, at).len(), 2);
        assert!(split_songs(&p, &p.music, &[a], Ticks::from_seconds(6)).is_none());
        let music = split_songs(&p, &p.music, &[a], at).unwrap();
        assert_eq!(music.songs.len(), 3);
        assert_eq!(music.songs[0].id, a);
        assert_eq!((music.songs[1].start, music.songs[1].source_in), (at, at));
        Command::SetMusic {
            music,
            media: vec![],
        }
        .apply(&mut p)
        .unwrap();
        let after = song_spans(&p, Ticks::from_seconds(20));
        // What plays at each instant: file position (ms) and level.
        let heard = |spans: &[SongSpan], t: f64| -> Vec<(String, i64, u32)> {
            let mut v: Vec<(String, i64, u32)> = spans
                .iter()
                .filter(|s| s.start.as_seconds_f64() <= t && t < s.end().as_seconds_f64())
                .map(|s| {
                    let pos = s.source_start.as_seconds_f64() + t - s.start.as_seconds_f64();
                    #[allow(clippy::cast_possible_truncation)]
                    let ms = (pos * 1000.0).round() as i64;
                    (s.media.to_string(), ms, (s.crossfade_at(t) * 1e5) as u32)
                })
                .collect();
            v.sort_unstable();
            v
        };
        for t in [1.0, 4.2, 4.5, 4.7, 5.9, 8.0, 12.0] {
            assert_eq!(heard(&before, t), heard(&after, t), "at {t}");
        }
    }

    #[test]
    fn new_songs_go_after_the_last_or_where_dropped() {
        let mut p = show(5, &[6]);
        place(&mut p, 0, 3, 0, None); // 3..9
        let refs = vec![
            media(RefKind::Audio, Some(4)),
            media(RefKind::Audio, Some(2)),
        ];
        let starts = |m: &Music| m.songs.iter().map(|s| secs(s.start)).collect::<Vec<_>>();
        assert_eq!(starts(&add_songs(&p, &p.music, &refs, None)), [3, 9, 13]);
        let at = |s| Some(Ticks::from_seconds(s));
        assert_eq!(starts(&add_songs(&p, &p.music, &refs, at(20))), [3, 20, 24]);
        // Dropped at 2 s: 2..6 and 6..8 never make three with 3..9.
        assert_eq!(starts(&add_songs(&p, &p.music, &refs, at(2))), [3, 2, 6]);
        // A third on top of two overlapping songs goes after the last.
        let two = add_songs(&p, &p.music, &refs[..1], at(4));
        Command::SetMusic {
            music: two,
            media: refs[..1].to_vec(),
        }
        .apply(&mut p)
        .unwrap();
        assert_eq!(
            starts(&add_songs(&p, &p.music, &refs[1..], at(5))),
            [3, 4, 9]
        );
    }

    #[test]
    fn songs_added_together_never_stack_even_without_a_known_length() {
        let p = show(5, &[]);
        let refs: Vec<MediaRef> = (0..3).map(|_| media(RefKind::Audio, None)).collect();
        let m = add_songs(&p, &p.music, &refs, Some(Ticks::ZERO));
        let starts: Vec<Ticks> = m.songs.iter().map(|s| s.start).collect();
        let min = Music::MIN_SONG_LENGTH;
        assert_eq!(starts, [Ticks::ZERO, min, min * 2]);
        // Known lengths are pinned, so a file that grows cannot reach on.
        let known = media(RefKind::Audio, Some(6));
        let m = add_songs(&p, &p.music, std::slice::from_ref(&known), None);
        assert_eq!(m.songs[0].source_out, Some(Ticks::from_seconds(6)));
    }

    #[test]
    fn a_file_that_grows_moves_the_song_it_stacks_to_the_end_in_one_step() {
        let mut p = show(10, &[6, 6, 6]);
        place(&mut p, 0, 0, 0, None); // 0..6, untrimmed
        place(&mut p, 1, 6, 0, None); // 6..12
        place(&mut p, 2, 9, 0, None); // 9..15
        let before = p.clone();
        let mut longer = p.media_ref(p.music.songs[0].media).unwrap().clone();
        longer.duration = Some(Ticks::from_seconds(20)); // now 0..20
        let undo = Command::UpdateMedia { refs: vec![longer] }
            .apply(&mut p)
            .unwrap();
        assert!(!too_many_at_once(&p, &p.music));
        let starts: Vec<i64> = p.music.songs.iter().map(|s| secs(s.start)).collect();
        assert_eq!(starts, [0, 6, 20], "the third song moves after the end");
        // Music edits still validate afterwards.
        let moved = move_songs(&p, &p.music, &[p.music.songs[1].id], Ticks::SECOND);
        Command::SetMusic {
            music: moved,
            media: vec![],
        }
        .apply(&mut p.clone())
        .unwrap();
        undo.apply(&mut p).unwrap();
        assert_eq!(p, before, "one undo restores the file and the music");
    }

    #[test]
    fn crossfades_repeat_in_every_looped_pass() {
        let mut p = show(10, &[6, 6]); // show 40 s
        place(&mut p, 1, 4, 0, None); // a 0..6, b 4..10, pass 1 from 10 s
        let spans = song_spans(&p, Ticks::from_seconds(40));
        let pass = |song: usize| {
            spans
                .iter()
                .find(|s| s.pass == 1 && s.song == song)
                .unwrap()
        };
        let (a, b) = (pass(0), pass(1));
        assert_eq!((secs(a.start), secs(b.start)), (10, 14));
        assert!((a.crossfade_at(14.0) - 1.0).abs() < 1e-6);
        assert!(b.crossfade_at(14.0).abs() < 1e-6);
        assert!(a.crossfade_at(15.9) < 0.1 && b.crossfade_at(15.9) > 0.99);
        // The same fade as in the first pass, ten seconds later.
        let first = spans.iter().find(|s| s.pass == 0 && s.song == 0).unwrap();
        assert!((first.crossfade_at(5.0) - a.crossfade_at(15.0)).abs() < 1e-6);
        let power = a.crossfade_at(15.0).powi(2) + b.crossfade_at(15.0).powi(2);
        assert!((power - 1.0).abs() < 1e-5);
    }

    #[test]
    fn old_project_files_get_default_music() {
        let m: Music = serde_json::from_str("{}").unwrap();
        assert_eq!(m, Music::default());
        assert!(m.looped && m.duck);
    }
}
