//! Editor actions for songs on the music lane (#37,
//! docs/ux/decisions/song-editing.md): select, move, trim, split, remove.
//! Part of `editor_ui`; the pure gesture state lives in `song_view`.

use clipforge_core::music::{self, SongId};
use clipforge_core::{Command, Music};
use slint::ComponentHandle;

use super::Inner;
use crate::editor_view;
use crate::song_view::{self, SongDrag};
use crate::text_view::LaneGesture;
use crate::ui::EditorState;

impl Inner {
    // ----- selection --------------------------------------------------------

    /// Songs are selected: the inspector shows the music.
    pub(super) fn music_selected(&self) -> bool {
        !self.song_selection.is_empty()
    }

    /// Any clip or text selection (or Escape) leaves the songs.
    pub(super) fn leave_music(&mut self) {
        if !self.song_selection.is_empty() {
            self.song_selection.clear();
            self.history.seal();
        }
    }

    /// Enter or Space on the music lane: every song, so the inspector shows
    /// the music.
    pub(super) fn music_lane_pressed(&mut self) {
        if self.cancel_trim() {
            return;
        }
        self.leave_texts();
        self.selection.clear();
        self.song_selection = self.project.music.songs.iter().map(|s| s.id).collect();
        self.sync_all();
    }

    /// The song a Cmd/Ctrl press leaves selected for now and takes out on
    /// release if the pointer does not drag (as for texts).
    fn select_song(&mut self, id: SongId, shift: bool, toggle: bool) -> Option<SongId> {
        self.leave_texts();
        self.selection.clear();
        if shift {
            let anchor = self.song_selection.last().copied();
            self.song_selection = match anchor {
                Some(a) => song_view::time_range(&self.project, &self.project.music, a, id),
                None => vec![id],
            };
        } else if toggle {
            if self.song_selection.contains(&id) {
                return Some(id);
            }
            self.song_selection.push(id);
        } else if !self.song_selection.contains(&id) {
            self.song_selection = vec![id];
        }
        None
    }

    /// After undo, redo or any edit: songs that are gone leave the
    /// selection, and a drag in progress ends (its release changes nothing).
    pub(super) fn retain_song_selection(&mut self) {
        if self.song_drag.take().is_some() {
            self.show_snap_guide(None);
        }
        let music = &self.project.music;
        self.song_selection
            .retain(|id| music.songs.iter().any(|s| s.id == *id));
    }

    // ----- gestures ---------------------------------------------------------

    /// The music as shown: a drag in progress, else the project's.
    pub(super) fn display_music(&self) -> &Music {
        self.song_drag
            .as_ref()
            .map_or(&self.project.music, |d| &d.current)
    }

    /// Press on a song block (`code` 0 body, 1 start edge, 2 end edge) at
    /// strip x.
    pub(super) fn song_pressed(
        &mut self,
        index: i32,
        shift: bool,
        toggle: bool,
        code: i32,
        x: f32,
    ) {
        let Some(id) = usize::try_from(index)
            .ok()
            .and_then(|i| self.project.music.songs.get(i))
            .map(|s| s.id)
        else {
            return;
        };
        if self.cancel_trim() {
            return;
        }
        let gesture = LaneGesture::from_code(code);
        let deselect = if gesture == LaneGesture::Move {
            self.select_song(id, shift, toggle)
        } else {
            // An edge trims the pressed song only.
            self.select_song(id, false, false);
            None
        };
        let ids = if gesture == LaneGesture::Move {
            self.song_selection.clone()
        } else {
            vec![id]
        };
        let mut drag = SongDrag::new(&self.project.music, &ids, gesture, x);
        drag.deselect_on_release = deselect;
        self.song_drag = Some(drag);
        self.sync_all();
    }

    pub(super) fn song_dragged(&mut self, x: f32, invert_snap: bool) {
        let Some(mut drag) = self.song_drag.take() else {
            return;
        };
        if !drag.live && (x - drag.press_x).abs() < editor_view::DRAG_THRESHOLD {
            self.song_drag = Some(drag);
            return;
        }
        drag.live = true;
        let raw_dt = song_view::time_at_strip_x(x.max(0.0), self.pps)
            - song_view::time_at_strip_x(drag.press_x.max(0.0), self.pps);
        let clips = self.display_clips();
        let targets = song_view::snap_targets(
            &self.project,
            &drag.original,
            &clips,
            self.playhead,
            &drag.ids,
        );
        let guide = drag.step(
            &self.project,
            raw_dt,
            &targets,
            self.pps,
            self.project.settings.frame_rate,
            self.snapping != invert_snap,
        );
        let guide_x = guide.map(|t| editor_view::x_at_time(&clips, &self.display_boxes(), t));
        drop(clips);
        self.show_snap_guide(guide_x);
        self.song_drag = Some(drag);
        self.sync_music();
    }

    /// Release: the move or trim is one undo step.
    pub(super) fn song_released(&mut self) {
        let Some(drag) = self.song_drag.take() else {
            return;
        };
        self.show_snap_guide(None);
        if let Some(id) = drag.release_deselects() {
            self.song_selection.retain(|s| *s != id);
        }
        if drag.current == drag.original || self.project.music != drag.original {
            self.sync_all();
            return;
        }
        self.apply(Command::SetMusic {
            music: drag.current,
            media: Vec::new(),
        });
        self.preview_dirty = true;
    }

    /// Escape during a song drag: everything back where it was.
    pub(super) fn cancel_song_drag(&mut self) -> bool {
        if self.song_drag.take().is_none() {
            return false;
        }
        self.show_snap_guide(None);
        self.sync_music();
        true
    }

    /// Right-click on a song: it joins (or becomes) the selection, so the
    /// menu acts on what is highlighted.
    pub(super) fn song_context(&mut self, index: i32) {
        let Some(id) = usize::try_from(index)
            .ok()
            .and_then(|i| self.project.music.songs.get(i))
            .map(|s| s.id)
        else {
            return;
        };
        if !self.song_selection.contains(&id) {
            self.select_song(id, false, false);
        }
        self.sync_all();
    }

    // ----- edits ------------------------------------------------------------

    /// Cmd/Ctrl+B, the Edit menu and the song menu: cut the selected songs
    /// under the playhead (else every song there) into two. One undo step.
    pub(super) fn split_songs_at_playhead(&mut self) {
        let ids = song_view::split_targets(
            &self.project,
            &self.project.music,
            &self.song_selection,
            self.playhead,
        );
        let Some(music) =
            music::split_songs(&self.project, &self.project.music, &ids, self.playhead)
        else {
            return;
        };
        self.apply(Command::SetMusic {
            music,
            media: Vec::new(),
        });
    }

    /// Delete with songs selected: those songs go, in one undo step.
    pub(super) fn remove_selected_songs(&mut self) -> bool {
        if self.song_selection.is_empty() {
            return false;
        }
        let mut music = self.project.music.clone();
        music.songs.retain(|s| !self.song_selection.contains(&s.id));
        self.song_selection.clear();
        self.apply(Command::SetMusic {
            music,
            media: Vec::new(),
        });
        self.preview_dirty = true;
        self.sync_all();
        true
    }

    /// Whether Cmd/Ctrl+B would cut a song now (menu state).
    pub(super) fn sync_can_split(&self) {
        if let Some(w) = self.state() {
            let can = !song_view::split_targets(
                &self.project,
                &self.project.music,
                &self.song_selection,
                self.playhead,
            )
            .is_empty();
            w.global::<EditorState>().set_can_split_songs(can);
        }
    }
}

#[cfg(test)]
mod tests {
    use clipforge_core::{Clip, MediaId, MediaRef, RefKind, Ticks};

    use super::*;

    fn s(n: i64) -> Ticks {
        Ticks::from_seconds(n)
    }

    /// Three 4 s photos (12 s) and songs of the given lengths, back to back.
    fn setup(i: &mut Inner, songs: &[i64]) -> Vec<SongId> {
        let photo = MediaRef::new(MediaId::new(), RefKind::Photo, "/p.jpg");
        i.apply(Command::InsertClips {
            entries: (0..3).map(|k| (k, Clip::photo(photo.id, s(4)))).collect(),
            media: vec![photo],
        });
        let refs: Vec<MediaRef> = songs
            .iter()
            .map(|d| MediaRef {
                duration: Some(s(*d)),
                ..MediaRef::new(MediaId::new(), RefKind::Audio, "/a.mp3")
            })
            .collect();
        let cmd = i.songs_command(refs).unwrap();
        i.apply(cmd);
        i.snapping = false;
        i.project.music.songs.iter().map(|s| s.id).collect()
    }

    /// Strip x of time `t` at the default zoom (the strip is time × zoom).
    fn x(t: Ticks) -> f32 {
        #[allow(clippy::cast_possible_truncation)]
        let secs = t.as_seconds_f64() as f32;
        secs * editor_view::DEFAULT_PIXELS_PER_SECOND
    }

    #[test]
    fn clicks_select_songs_and_delete_removes_only_those() {
        let env = crate::test_support::env();
        let c = env.editor();
        let mut i = c.inner.borrow_mut();
        let ids = setup(&mut i, &[3, 3, 3]);
        i.song_pressed(1, false, false, 0, x(s(4)));
        i.song_released();
        assert_eq!(i.song_selection, vec![ids[1]]);
        assert!(i.music_selected(), "the inspector shows the music");
        i.song_pressed(2, false, true, 0, x(s(7)));
        i.song_released();
        assert_eq!(i.song_selection, vec![ids[1], ids[2]]);
        // A Cmd/Ctrl click on a selected song takes it out again.
        i.song_pressed(2, false, true, 0, x(s(7)));
        i.song_released();
        assert_eq!(i.song_selection, vec![ids[1]]);
        i.song_pressed(0, true, false, 0, x(s(1)));
        i.song_released();
        assert_eq!(i.song_selection, vec![ids[0], ids[1]], "Shift: a range");
        i.delete_selected();
        let left: Vec<SongId> = i.project.music.songs.iter().map(|s| s.id).collect();
        assert_eq!(left, vec![ids[2]]);
        assert!(i.project.clips.len() == 3, "clips stay");
        i.undo();
        assert_eq!(i.project.music.songs.len(), 3, "one undo step");
    }

    #[test]
    fn a_drag_moves_a_song_in_one_undo_step_and_escape_cancels() {
        let env = crate::test_support::env();
        let c = env.editor();
        let mut i = c.inner.borrow_mut();
        let ids = setup(&mut i, &[3, 3]);
        let press = x(s(4));
        i.song_pressed(1, false, false, 0, press);
        i.song_dragged(press + x(s(5)), false);
        assert_eq!(i.display_music().songs[1].start, s(8), "shown live");
        assert_eq!(i.project.music.songs[1].start, s(3), "not applied yet");
        i.song_released();
        assert_eq!(i.project.music.songs[1].start, s(8));
        assert_eq!(i.project.music.songs[1].id, ids[1]);
        i.undo();
        assert_eq!(i.project.music.songs[1].start, s(3));
        // Escape puts it back.
        i.song_pressed(1, false, false, 0, press);
        i.song_dragged(press + x(s(5)), false);
        i.clear_selection();
        assert!(i.song_drag.is_none());
        i.song_released();
        assert_eq!(i.project.music.songs[1].start, s(3));
    }

    /// Press, move in steps and release at strip-window position `from`.
    fn pointer_drag(w: &crate::ui::MainWindow, from: slint::LogicalPosition, dx: f32) {
        use slint::platform::{PointerEventButton, WindowEvent};
        let at = |x: f32| slint::LogicalPosition::new(x, from.y);
        let win = w.window();
        win.dispatch_event(WindowEvent::PointerMoved { position: from });
        win.dispatch_event(WindowEvent::PointerPressed {
            position: from,
            button: PointerEventButton::Left,
        });
        for k in 1..=10 {
            #[allow(clippy::cast_precision_loss)]
            let step = dx * k as f32 / 10.0;
            win.dispatch_event(WindowEvent::PointerMoved {
                position: at(from.x + step),
            });
        }
        win.dispatch_event(WindowEvent::PointerReleased {
            position: at(from.x + dx),
            button: PointerEventButton::Left,
        });
    }

    /// The real window: the blocks must survive the press (a rebuilt model
    /// drops the pressed element, and with it the drag).
    #[test]
    fn songs_move_and_trim_with_the_pointer_on_the_lane() {
        use i_slint_backend_testing::ElementHandle;
        use slint::Model;
        let env = crate::test_support::env();
        env.window
            .window()
            .set_size(slint::LogicalSize::new(1400.0, 860.0));
        env.window.show().unwrap();
        let c = env.editor();
        setup(&mut c.inner.borrow_mut(), &[3]);
        c.inner.borrow_mut().sync_all();
        let title = env
            .window
            .global::<EditorState>()
            .get_song_blocks()
            .row_data(0)
            .unwrap()
            .title;
        let block = || {
            ElementHandle::find_by_accessible_label(&env.window, &title)
                .next()
                .expect("song block")
        };
        let (pos, size) = (block().absolute_position(), block().size());
        let mid = slint::LogicalPosition::new(pos.x + size.width / 2.0, pos.y + size.height / 2.0);
        pointer_drag(&env.window, mid, x(s(2)));
        assert_eq!(c.inner.borrow().project.music.songs[0].start, s(2), "moved");
        let (pos, size) = (block().absolute_position(), block().size());
        let end = slint::LogicalPosition::new(pos.x + size.width - 3.0, pos.y + size.height / 2.0);
        pointer_drag(&env.window, end, -x(s(1)));
        let song = &c.inner.borrow().project.music.songs[0];
        assert_eq!(song.start, s(2), "the end edge does not move the song");
        assert_eq!(song.source_out, Some(s(2)), "trimmed by a second");
    }

    /// The real inspector: typing into the fade fields reaches the project.
    /// Reported against v0.6.3: the later song's block covered the earlier
    /// one's end handle. Selected or not, both can be dragged.
    fn trim_both_edges_in_an_overlap(selected: Option<usize>) {
        use i_slint_backend_testing::ElementHandle;
        let env = crate::test_support::env();
        let w = &env.window;
        w.window().set_size(slint::LogicalSize::new(1400.0, 1000.0));
        w.show().unwrap();
        let c = env.editor();
        let ids = {
            let mut i = c.inner.borrow_mut();
            let ids = setup(&mut i, &[6, 6]);
            // The second song starts 2 s before the first one ends.
            let mut music = i.project.music.clone();
            music.songs[1].start = s(4);
            i.apply(Command::SetMusic {
                music,
                media: Vec::new(),
            });
            i.song_selection = selected.map(|k| ids[k]).into_iter().collect();
            i.sync_all();
            ids
        };
        i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_secs(1));
        let songs: Vec<_> = ElementHandle::find_by_accessible_label(w, "a.mp3")
            .filter(|e| {
                e.accessible_role() == Some(i_slint_backend_testing::AccessibleRole::ListItem)
                    && e.accessible_item_selectable() == Some(true)
            })
            .collect();
        assert_eq!(songs.len(), 2);
        let edge = |k: usize, end: bool| {
            let (p, z) = (songs[k].absolute_position(), songs[k].size());
            let dx = if end { z.width - 3.0 } else { 3.0 };
            slint::LogicalPosition::new(p.x + dx, p.y + z.height / 2.0)
        };
        let (end_of_first, start_of_second) = (edge(0, true), edge(1, false));
        let second = x(s(1));
        pointer_drag(w, end_of_first, -second);
        {
            let i = c.inner.borrow();
            let first = &i.project.music.songs[0];
            let len = clipforge_core::music::song_length(&i.project, first);
            let got = (first.start + len).as_seconds_f64();
            assert!((got - 5.0).abs() < 0.1, "{selected:?}: ends at {got}");
            assert_eq!(i.song_selection, vec![ids[0]], "{selected:?}");
            assert_eq!(i.project.music.songs[1].start, s(4), "{selected:?}");
        }
        pointer_drag(w, start_of_second, second / 2.0);
        let i = c.inner.borrow();
        let got = i.project.music.songs[1].start.as_seconds_f64();
        assert!((got - 4.5).abs() < 0.1, "{selected:?}: starts at {got}");
        assert_eq!(i.song_selection, vec![ids[1]], "{selected:?}");
    }

    #[test]
    fn both_edges_in_an_overlap_can_be_trimmed() {
        trim_both_edges_in_an_overlap(None);
    }

    #[test]
    fn both_edges_can_be_trimmed_with_the_first_song_selected() {
        trim_both_edges_in_an_overlap(Some(0));
    }

    #[test]
    fn both_edges_can_be_trimmed_with_the_second_song_selected() {
        trim_both_edges_in_an_overlap(Some(1));
    }

    #[test]
    fn the_fade_fields_change_the_music() {
        use i_slint_backend_testing::ElementHandle;
        let env = crate::test_support::env();
        env.window
            .window()
            .set_size(slint::LogicalSize::new(1400.0, 1400.0));
        env.window.show().unwrap();
        let c = env.editor();
        {
            let mut i = c.inner.borrow_mut();
            setup(&mut i, &[10]);
            i.song_pressed(0, false, false, 0, x(s(1)));
            i.song_released();
            i.sync_all();
        }
        env.window
            .global::<crate::ui::InspectorSections>()
            .set_fades(true);
        i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_secs(1));
        for (name, value) in [("Fade in, seconds", "4.25"), ("Fade out, seconds", "5,5")] {
            let field = ElementHandle::find_by_accessible_label(&env.window, name)
                .next()
                .expect("field");
            field.set_accessible_value(value);
            i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(100));
        }
        env.window.global::<EditorState>().invoke_duration_finish();
        let i = c.inner.borrow();
        let music = &i.project.music;
        assert_eq!(music.fade_in, Ticks::from_millis(4_250));
        assert_eq!(music.fade_out, Ticks::from_millis(5_500));
    }

    #[test]
    fn edges_trim_and_cmd_flips_snapping_to_the_playhead() {
        let env = crate::test_support::env();
        let c = env.editor();
        let mut i = c.inner.borrow_mut();
        setup(&mut i, &[10]);
        i.playhead = Ticks::from_millis(6_500);
        let end = x(s(10));
        // Snapping is off; Cmd/Ctrl turns it on for this drag.
        i.song_pressed(0, false, false, 2, end);
        i.song_dragged(end - x(Ticks::from_millis(3_450)), true);
        i.song_released();
        assert_eq!(
            i.project.music.songs[0].source_out,
            Some(Ticks::from_millis(6_500))
        );
        i.song_pressed(0, false, false, 1, 0.0);
        i.song_dragged(x(s(2)), false);
        i.song_released();
        let song = &i.project.music.songs[0];
        assert_eq!((song.start, song.source_in), (s(2), s(2)));
    }

    #[test]
    fn fit_to_music_ends_the_show_where_placed_and_trimmed_music_ends() {
        let env = crate::test_support::env();
        let c = env.editor();
        let mut i = c.inner.borrow_mut();
        setup(&mut i, &[10, 10]);
        let mut music = i.project.music.clone();
        // A gap from 10 s to 15 s, then 2..10 s of the second file.
        music.songs[1].start = s(15);
        music.songs[1].source_in = s(2);
        i.apply(Command::SetMusic {
            music,
            media: vec![],
        });
        assert_eq!(clipforge_core::music::music_end(&i.project), s(23));
        i.fit_to_music();
        let total = clipforge_core::timeline::total_duration(&i.project.clips);
        let off = if total > s(23) {
            total - s(23)
        } else {
            s(23) - total
        };
        assert!(off < Ticks::from_millis(10), "the show lasts {total:?}");
    }

    #[test]
    fn split_cuts_the_song_under_the_playhead_in_one_undo_step() {
        let env = crate::test_support::env();
        let c = env.editor();
        let mut i = c.inner.borrow_mut();
        setup(&mut i, &[6, 6]);
        i.playhead = s(2);
        i.split_songs_at_playhead();
        assert_eq!(i.project.music.songs.len(), 3);
        assert_eq!(i.project.music.songs[1].start, s(2));
        assert_eq!(i.project.music.songs[1].source_in, s(2));
        i.undo();
        assert_eq!(i.project.music.songs.len(), 2);
        // Nothing under the playhead: nothing happens.
        i.playhead = s(12);
        i.split_songs_at_playhead();
        assert_eq!(i.project.music.songs.len(), 2);
    }

    #[test]
    fn dropped_songs_start_at_the_drop_unless_three_would_play() {
        let env = crate::test_support::env();
        let c = env.editor();
        let mut i = c.inner.borrow_mut();
        setup(&mut i, &[6]);
        let song = MediaRef {
            duration: Some(s(4)),
            ..MediaRef::new(MediaId::new(), RefKind::Audio, "/b.mp3")
        };
        let cmd = i.songs_command_at(vec![song.clone()], Some(s(20))).unwrap();
        i.apply(cmd);
        assert_eq!(i.project.music.songs[1].start, s(20));
        let cmd = i.songs_command_at(vec![song.clone()], Some(s(3))).unwrap();
        i.apply(cmd);
        assert_eq!(i.project.music.songs[2].start, s(3), "overlaps one song");
        let cmd = i.songs_command_at(vec![song], Some(s(4))).unwrap();
        i.apply(cmd);
        assert_eq!(i.project.music.songs[3].start, s(24), "after the last song");
    }

    /// At the highest zoom a four-minute song is ~48,000 px wide; only the
    /// part in view is drawn (a clipped element that wide rendered black),
    /// and the visible part still drags the song by the pointer's distance.
    #[test]
    fn a_long_song_at_the_highest_zoom_draws_only_what_is_in_view() {
        use i_slint_backend_testing::ElementHandle;
        use slint::Model;
        use slint::platform::WindowEvent;
        let env = crate::test_support::env();
        env.window
            .window()
            .set_size(slint::LogicalSize::new(1400.0, 860.0));
        env.window.show().unwrap();
        let c = env.editor();
        setup(&mut c.inner.borrow_mut(), &[240]);
        let state = env.window.global::<EditorState>();
        ElementHandle::find_by_accessible_label(&env.window, "Timeline zoom")
            .next()
            .expect("zoom slider")
            .set_accessible_value("200");
        let title = state.get_song_blocks().row_data(0).unwrap().title;
        let block = || {
            ElementHandle::find_by_accessible_label(&env.window, &title)
                .next()
                .expect("song block")
        };
        // Wide enough for any view and its margin, far below the song.
        let limit = 1400.0 + 2.0 * 64.0 + 2.0;
        assert!(block().size().width <= limit, "{}", block().size().width);
        // Scroll a long way into the song (wheel notches over the lanes).
        let bar = ElementHandle::find_by_accessible_label(&env.window, "Timeline position")
            .next()
            .expect("scrollbar");
        let over = slint::LogicalPosition::new(
            bar.absolute_position().x + bar.size().width / 2.0,
            bar.absolute_position().y - 4.0,
        );
        let win = env.window.window();
        win.dispatch_event(WindowEvent::PointerMoved { position: over });
        for _ in 0..40 {
            win.dispatch_event(WindowEvent::PointerScrolled {
                position: over,
                delta_x: 0.0,
                delta_y: -60.0,
            });
        }
        slint::platform::update_timers_and_animations();
        let (pos, size) = (block().absolute_position(), block().size());
        assert!(size.width <= limit, "{}", size.width);
        let view_left = bar.absolute_position().x;
        assert!(
            (pos.x - (view_left - 64.0)).abs() < 1.5,
            "drawn from just before the view: {} {view_left}",
            pos.x
        );
        // A drag in the view moves the song by 2 s.
        let mid = slint::LogicalPosition::new(view_left + 300.0, pos.y + size.height / 2.0);
        pointer_drag(&env.window, mid, 400.0);
        assert_eq!(c.inner.borrow().project.music.songs[0].start, s(2));
    }

    /// A song imported into the library (read by ffmpeg) and added through
    /// `songs_command` sounds in the preview from the start and mid-show,
    /// and still does after a move and a trim with the pointer (#37).
    #[test]
    fn a_library_song_sounds_in_the_preview_after_a_pointer_move_and_trim() {
        use crate::player::tests::{preview_mix, rms};
        use i_slint_backend_testing::ElementHandle;
        use slint::Model;
        let Some(env) = crate::test_support::env_with_ffmpeg() else {
            return;
        };
        let Some(cli) = clipforge_media::FfmpegCli::discover() else {
            return;
        };
        env.window
            .window()
            .set_size(slint::LogicalSize::new(1400.0, 860.0));
        env.window.show().unwrap();
        let ids = env.import(&["audio_stereo.m4a"], None);
        let record = env.library.catalogue().get(ids[0]).unwrap();
        let song = editor_view::media_ref_for(&record).expect("a readable song");
        assert!(song.duration.is_some_and(|d| d > Ticks::ZERO), "{song:?}");
        let c = env.editor();
        {
            let mut i = c.inner.borrow_mut();
            let photo = MediaRef::new(MediaId::new(), RefKind::Photo, "/p.jpg");
            i.apply(Command::InsertClips {
                entries: (0..3).map(|k| (k, Clip::photo(photo.id, s(4)))).collect(),
                media: vec![photo],
            });
            let cmd = i.songs_command(vec![song]).unwrap();
            i.apply(cmd);
            i.snapping = false;
            i.sync_all();
        }
        let loud = |from: i64| {
            let i = c.inner.borrow();
            rms(&preview_mix(&i.project, &cli, s(from), 0.5))
        };
        assert!(loud(0) > 0.01, "as added: {}", loud(0));
        assert!(loud(1) > 0.01, "as added, mid-show: {}", loud(1));
        let title = env
            .window
            .global::<EditorState>()
            .get_song_blocks()
            .row_data(0)
            .unwrap()
            .title;
        let block = || {
            ElementHandle::find_by_accessible_label(&env.window, &title)
                .next()
                .expect("song block")
        };
        let (pos, size) = (block().absolute_position(), block().size());
        let mid = slint::LogicalPosition::new(pos.x + size.width / 2.0, pos.y + size.height / 2.0);
        pointer_drag(&env.window, mid, x(s(2)));
        assert_eq!(c.inner.borrow().project.music.songs[0].start, s(2), "moved");
        let (pos, size) = (block().absolute_position(), block().size());
        let start = slint::LogicalPosition::new(pos.x + 3.0, pos.y + size.height / 2.0);
        pointer_drag(&env.window, start, x(Ticks::from_millis(500)));
        assert!(
            c.inner.borrow().project.music.songs[0].source_in > Ticks::ZERO,
            "trimmed"
        );
        assert!(loud(1) < 1e-4, "silent before the song: {}", loud(1));
        assert!(loud(3) > 0.01, "moved and trimmed: {}", loud(3));
    }
}
