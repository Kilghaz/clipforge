//! Editor actions for music, captions and title cards
//! (docs/ux/decisions/m5-music-titles.md). Part of `editor_ui`; works on
//! the same `Inner` state.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use clipforge_core::music::{add_songs, music_end, song_length};
use clipforge_core::project::TitleBackground;
use clipforge_core::timeline::{fit_photo_duration, total_duration};
use clipforge_core::{Clip, Command, MediaRef, Music, TextItem, Ticks};
use clipforge_library::ProbeState;
use clipforge_media::MediaKind;
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use super::Inner;
use crate::editor_view::media_ref_for;
use crate::format;
use crate::song_view;
use crate::ui::{CrossfadeView, EditorState, MusicFadeView, SongBlockView, SongItem, Strings};

/// Songs picked with "Add music…" are given up on after this long.
const PENDING_SONG_TIMEOUT: Duration = Duration::from_secs(120);
/// Length of a new title card.
const TITLE_DURATION: Ticks = Ticks::from_seconds(4);

/// Songs picked with "Add music…", waiting for the library to read them.
#[derive(Debug, Default)]
pub(super) struct PendingSongs {
    paths: Vec<PathBuf>,
    since: Option<Instant>,
    last_poll: Option<Instant>,
}

impl Inner {
    // ----- music ------------------------------------------------------------

    fn set_music(&mut self, music: Music, media: Vec<MediaRef>) {
        self.apply(Command::SetMusic { music, media });
    }

    /// "Remove song" on inspector row `row` (rows follow the timeline).
    pub(super) fn song_remove(&mut self, row: i32) {
        let mut music = self.project.music.clone();
        let order = song_view::timeline_order(&music);
        let Some(i) = usize::try_from(row)
            .ok()
            .and_then(|r| order.get(r).copied())
        else {
            return;
        };
        music.songs.remove(i);
        self.set_music(music, Vec::new());
    }

    /// Delete with the music selected: remove every song.
    pub(super) fn remove_all_songs(&mut self) {
        if self.project.music.songs.is_empty() {
            return;
        }
        let music = Music {
            songs: Vec::new(),
            ..self.project.music.clone()
        };
        self.set_music(music, Vec::new());
    }

    pub(super) fn music_volume(&mut self, percent: f32) {
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let volume_percent = percent.round().clamp(0.0, f32::from(Music::MAX_VOLUME)) as u16;
        if volume_percent == self.project.music.volume_percent {
            return;
        }
        let music = Music {
            volume_percent,
            ..self.project.music.clone()
        };
        self.set_music(music, Vec::new());
    }

    pub(super) fn music_fades(&mut self, fade_in: f32, fade_out: f32) {
        let secs = |s: f32| Ticks::from_seconds_f64(f64::from(s.max(0.0)));
        let music = Music {
            fade_in: secs(fade_in),
            fade_out: secs(fade_out),
            ..self.project.music.clone()
        };
        if music != self.project.music {
            self.set_music(music, Vec::new());
        }
    }

    pub(super) fn music_loop(&mut self, looped: bool) {
        let music = Music {
            looped,
            ..self.project.music.clone()
        };
        self.set_music(music, Vec::new());
    }

    pub(super) fn music_duck(&mut self, duck: bool) {
        let music = Music {
            duck,
            ..self.project.music.clone()
        };
        self.set_music(music, Vec::new());
    }

    /// Every photo gets the same duration so the show ends with the last
    /// song (gaps and trims count). One undo step.
    pub(super) fn fit_to_music(&mut self) {
        let target = music_end(&self.project);
        let photos: Vec<usize> = (0..self.project.clips.len())
            .filter(|&i| self.project.clips[i].is_photo())
            .collect();
        if target <= Ticks::ZERO || photos.is_empty() {
            return;
        }
        let Some(duration) = fit_photo_duration(&self.project.clips, target) else {
            return;
        };
        self.apply(Command::SetPhotoDuration {
            indices: photos,
            duration,
        });
        self.preview_dirty = true;
    }

    /// Adds `refs` (audio) as songs after the last song, in the same undo
    /// step as `clips_command` when given.
    pub(super) fn songs_command(&self, refs: Vec<MediaRef>) -> Option<Command> {
        self.songs_command_at(refs, None)
    }

    /// Adds `refs` as songs back to back from `at` (a drop on the music
    /// lane), or after the last song when `at` is `None` or would make
    /// three songs play at once.
    pub(super) fn songs_command_at(
        &self,
        refs: Vec<MediaRef>,
        at: Option<Ticks>,
    ) -> Option<Command> {
        if refs.is_empty() {
            return None;
        }
        let music = add_songs(&self.project, &self.project.music, &refs, at);
        Some(Command::SetMusic { music, media: refs })
    }

    /// The audio extensions "Add music…" offers.
    pub(super) fn audio_extensions() -> Vec<&'static str> {
        MediaKind::supported_extensions()
            .filter(|e| MediaKind::from_extension(e) == MediaKind::Audio)
            .collect()
    }

    /// "Add music…": import the `picked` audio files into the library (the
    /// caller picked them with no borrow held), and add each one as a song
    /// once it has been read.
    pub(super) fn add_music(&mut self, picked: Vec<PathBuf>) {
        if picked.is_empty() {
            return;
        }
        self.library.import(picked.clone());
        self.pending_songs.paths.extend(picked);
        self.pending_songs.since = Some(Instant::now());
        self.poll_pending_songs(true);
    }

    /// Adds picked songs that the library has finished reading. Called from
    /// the timer; polls four times a second.
    pub(super) fn poll_pending_songs(&mut self, now_please: bool) {
        if self.pending_songs.paths.is_empty() {
            return;
        }
        let now = Instant::now();
        if !now_please
            && self
                .pending_songs
                .last_poll
                .is_some_and(|t| now.duration_since(t) < Duration::from_millis(250))
        {
            return;
        }
        self.pending_songs.last_poll = Some(now);
        let mut ready = Vec::new();
        let mut failed = 0usize;
        {
            let cat = self.library.catalogue();
            self.pending_songs
                .paths
                .retain(|path| match cat.find_by_path(path).ok().flatten() {
                    Some(record) if record.probe == ProbeState::Done => {
                        match media_ref_for(&record) {
                            Some(r) if r.kind == clipforge_core::RefKind::Audio => ready.push(r),
                            _ => failed += 1,
                        }
                        false
                    }
                    Some(record) if matches!(record.probe, ProbeState::Failed(_)) => {
                        failed += 1;
                        false
                    }
                    _ => true,
                });
        }
        if self
            .pending_songs
            .since
            .is_some_and(|t| now.duration_since(t) > PENDING_SONG_TIMEOUT)
        {
            failed += self.pending_songs.paths.len();
            self.pending_songs.paths.clear();
        }
        let added = ready.len();
        if let Some(cmd) = self.songs_command(ready) {
            self.apply(cmd);
            self.status_text(|s| {
                s.set_count(count(added));
                s.get_added_songs()
            });
        } else if failed > 0 {
            self.status_text(|s| {
                s.set_count(count(failed));
                s.get_skipped_items()
            });
        }
    }

    // ----- title cards ------------------------------------------------------

    pub(super) fn title_background_changed(&mut self, index: i32) {
        let background = TitleBackground::from_index(usize::try_from(index).unwrap_or(0));
        let indices: Vec<usize> = self
            .targets()
            .into_iter()
            .filter(|&i| self.project.clips[i].is_title())
            .collect();
        if indices.is_empty() {
            return;
        }
        self.apply(Command::SetTitleBackground {
            indices,
            background,
        });
        self.preview_dirty = true;
    }

    /// A black colour card at the start (or end) with a large text over
    /// it; the text is selected with its inline editor open.
    pub(super) fn add_title(&mut self, closing: bool) {
        let Some(w) = self.state() else { return };
        let strings = w.global::<Strings>();
        let text = if closing {
            strings.get_closing_title().to_string()
        } else {
            self.project_path
                .as_ref()
                .and_then(|p| p.file_stem())
                .and_then(|s| s.to_str())
                .map(|s| s.trim_end_matches(".clipforge").to_owned())
                .unwrap_or_else(|| strings.get_opening_title().to_string())
        };
        let mut card = Clip::title(TitleBackground::Black, TITLE_DURATION);
        card.transition_in = self.project.settings.default_transition;
        let at = if closing { self.project.clips.len() } else { 0 };
        self.leave_music();
        self.leave_texts();
        let mut commands = vec![Command::InsertClips {
            entries: vec![(at, card)],
            media: Vec::new(),
        }];
        // The card's place after insertion.
        let mut clips = self.project.clips.clone();
        clips.insert(at, Clip::title(TitleBackground::Black, TITLE_DURATION));
        let place = clipforge_core::timeline::placements(&clips)[at];
        let mut item = TextItem::new(text, place.start, place.duration());
        item.style.points = 97;
        item.style.bold = true;
        let id = item.id;
        commands.push(Command::InsertTexts {
            entries: vec![(self.project.texts.len(), item)],
        });
        self.apply(Command::Batch { commands });
        self.selection.clear();
        self.text_selection = vec![id];
        self.editing_text = Some(id);
        self.playhead = place.start;
        self.preview_dirty = true;
        self.sync_all();
    }

    // ----- sync -------------------------------------------------------------

    /// Music lane and Music inspector.
    pub(super) fn sync_music(&self) {
        let Some(w) = self.state() else { return };
        let s = w.global::<EditorState>();
        let clips = self.display_clips();
        let boxes = self.display_boxes();
        let shown = self.display_music();
        let lane = song_view::music_lane(&self.project, shown, &clips, &boxes);
        let song_missing = |i: usize| {
            shown
                .songs
                .get(i)
                .and_then(|song| self.missing_path(&[song.media]))
                .map(|p| SharedString::from(p.display().to_string()))
        };
        let blocks: Vec<SongBlockView> = lane
            .blocks
            .iter()
            .map(|b| SongBlockView {
                missing: song_missing(b.song).is_some(),
                missing_path: song_missing(b.song).unwrap_or_default(),
                index: if b.repeat { -1 } else { count(b.song) },
                x: b.x,
                width: b.width,
                title: SharedString::from(b.title.as_str()),
                repeat: b.repeat,
                lead: b.lead,
                selected: !b.repeat
                    && shown
                        .songs
                        .get(b.song)
                        .is_some_and(|song| self.song_selection.contains(&song.id)),
            })
            .collect();
        super::update_rows(&self.song_blocks_model, blocks);
        let crossfades: Vec<CrossfadeView> = lane
            .crossfades
            .iter()
            .map(|(x, width)| CrossfadeView {
                x: *x,
                width: *width,
            })
            .collect();
        s.set_music_crossfades(ModelRc::new(VecModel::from(crossfades)));
        let fades: Vec<MusicFadeView> = lane
            .fades
            .iter()
            .map(|f| MusicFadeView {
                x: f.x,
                width: f.width,
                rising: f.rising,
            })
            .collect();
        s.set_music_fades(ModelRc::new(VecModel::from(fades)));
        s.set_music_show_end_x(lane.show_end_x);
        s.set_music_songs_end_x(lane.songs_end_x);
        s.set_music_selected(self.music_selected());
        s.set_music_selected_count(count(self.song_selection.len()));
        let music = &self.project.music;
        let songs: Vec<SongItem> = song_view::timeline_order(music)
            .into_iter()
            .map(|i| {
                let song = &music.songs[i];
                let m = self.project.media_ref(song.media);
                let gone = self.missing_path(&[song.media]);
                SongItem {
                    missing: gone.is_some(),
                    missing_path: gone
                        .map(|p| SharedString::from(p.display().to_string()))
                        .unwrap_or_default(),
                    title: SharedString::from(m.map(|m| m.name.as_str()).unwrap_or_default()),
                    duration_text: SharedString::from(
                        Some(song_length(&self.project, song))
                            .filter(|l| *l > Ticks::ZERO)
                            .map(format::duration)
                            .unwrap_or_default(),
                    ),
                }
            })
            .collect();
        s.set_songs(ModelRc::new(VecModel::from(songs)));
        s.set_music_volume(f32::from(music.volume_percent));
        #[allow(clippy::cast_possible_truncation)]
        {
            s.set_music_fade_in(music.fade_in.as_seconds_f64() as f32);
            s.set_music_fade_out(music.fade_out.as_seconds_f64() as f32);
        }
        s.set_music_loop(music.looped);
        s.set_music_duck(music.duck);
        let end = music_end(&self.project);
        s.set_music_length_text(format::duration(end).into());
        s.set_show_length_text(format::duration(total_duration(&self.project.clips)).into());
        s.set_can_fit_music(end > Ticks::ZERO && self.project.clips.iter().any(Clip::is_photo));
        self.sync_can_split();
    }

    /// Colour-card controls in the clip inspector.
    pub(super) fn sync_title_target(&self) {
        let Some(w) = self.state() else { return };
        let s = w.global::<EditorState>();
        let all = self.targets();
        let titles: Vec<&Clip> = all
            .iter()
            .map(|&i| &self.project.clips[i])
            .filter(|c| c.is_title())
            .collect();
        s.set_has_title_target(!titles.is_empty());
        // "Title" here means "a card without framing": colour cards and
        // collages (Duration instead of Photo duration, no Framing).
        let cards = all
            .iter()
            .filter(|&&i| self.project.clips[i].is_title() || self.project.clips[i].is_collage())
            .count();
        s.set_only_title_target(cards > 0 && cards == all.len());
        if let Some(clipforge_core::ClipSource::Title { background, .. }) =
            titles.first().map(|c| &c.source)
        {
            s.set_title_background_index(i32::try_from(background.index()).unwrap_or(0));
        }
    }

    /// Shows a transient status line built from the `Strings` global.
    pub(super) fn status_text(&mut self, build: impl FnOnce(&Strings<'_>) -> SharedString) {
        let Some(w) = self.state() else { return };
        let text = build(&w.global::<Strings>());
        self.status_since = Some(Instant::now());
        w.global::<EditorState>().set_status_text(text);
    }
}

fn count(n: usize) -> i32 {
    i32::try_from(n).unwrap_or(i32::MAX)
}
