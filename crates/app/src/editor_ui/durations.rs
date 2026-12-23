//! The inspector's duration fields (docs/ux/components/duration-field.md):
//! exact times to the hundredth of a second. Part of `editor_ui`.

use std::cell::RefCell;
use std::rc::Rc;

use clipforge_core::{ClipId, TextId, Ticks};
use slint::ComponentHandle;

use super::Inner;
use crate::format;
use crate::ui::{DurationKind, EditorState};

/// A typed duration that is not applied yet, and what was selected then.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct PendingDuration {
    kind: DurationKind,
    seconds: f32,
    selection: (Vec<ClipId>, Vec<TextId>),
}

/// Seconds from a field as an exact time: hundredths, not the nearest `f32`.
pub(super) fn exact(seconds: f32) -> Ticks {
    #[allow(clippy::cast_possible_truncation)]
    let hundredths = (f64::from(seconds) * 100.0).round().max(0.0) as i64;
    Ticks::from_millis(hundredths * 10)
}

pub(super) fn wire(inner: &Rc<RefCell<Inner>>, state: &EditorState<'_>) {
    state.on_parse_seconds(|text| {
        #[allow(clippy::cast_possible_truncation)]
        format::parse_time(&text).map_or(-1.0, |t| t.as_seconds_f64() as f32)
    });
    let i = Rc::clone(inner);
    state.on_duration_typing(move |kind, secs| i.borrow_mut().duration_typing(kind, secs));
    let i = Rc::clone(inner);
    state.on_duration_commit(move |kind, secs| i.borrow_mut().duration_commit(kind, secs));
    let i = Rc::clone(inner);
    state.on_duration_finish(move || i.borrow_mut().duration_finish());
}

impl Inner {
    /// Clips and texts the duration fields act on now.
    fn duration_selection(&self) -> (Vec<ClipId>, Vec<TextId>) {
        let clips = self.targets();
        (
            clips.iter().map(|&i| self.project.clips[i].id).collect(),
            self.text_selection.clone(),
        )
    }

    /// Typing: remembered until Enter or until the field is left. Below
    /// zero: what stands there is not a time.
    pub(super) fn duration_typing(&mut self, kind: DurationKind, seconds: f32) {
        // Another field: what was typed in the one before counts.
        if self
            .pending_duration
            .as_ref()
            .is_some_and(|p| p.kind != kind)
        {
            self.duration_finish();
        }
        self.pending_duration = (seconds >= 0.0).then(|| PendingDuration {
            kind,
            seconds,
            selection: self.duration_selection(),
        });
    }

    /// Leaving the field applies what was typed, but never to something
    /// selected since.
    pub(super) fn duration_finish(&mut self) {
        let Some(p) = self.pending_duration.take() else {
            return;
        };
        if p.selection == self.duration_selection() {
            self.duration_commit(p.kind, p.seconds);
        }
        if let Some(w) = self.state() {
            let s = w.global::<EditorState>();
            s.set_duration_reset_kind(p.kind);
            s.set_duration_reset(s.get_duration_reset().wrapping_add(1));
        }
    }

    /// Enter, a step or a preset: one undo step; nothing if it is the
    /// duration already.
    pub(super) fn duration_commit(&mut self, kind: DurationKind, seconds: f32) {
        // A step or preset does not leave the field typed into before.
        if self.pending_duration.take_if(|p| p.kind == kind).is_none() {
            self.duration_finish();
        }
        let t = exact(seconds);
        let at_least = |min| t.max(Ticks::from_millis(min));
        match kind {
            DurationKind::Photo => self.set_duration(at_least(100)),
            DurationKind::Transition => self.set_transition_duration(at_least(100)),
            DurationKind::Text => self.text_duration(t),
            DurationKind::TextEnter => self.text_enter_duration(t),
            DurationKind::TextExit => self.text_exit_duration(t),
            DurationKind::MusicFadeIn => {
                let out = self.project.music.fade_out;
                self.music_fades(t, out);
            }
            DurationKind::MusicFadeOut => {
                let fade_in = self.project.music.fade_in;
                self.music_fades(fade_in, t);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use clipforge_core::{Clip, Command, MediaId, MediaRef, RefKind};
    use i_slint_backend_testing::{AccessibleRole, ElementHandle};
    use slint::SharedString;
    use slint::platform::{Key, WindowEvent};

    use super::*;

    fn photos(i: &mut Inner) {
        let photo = MediaRef::new(MediaId::new(), RefKind::Photo, "/p.jpg");
        i.apply(Command::InsertClips {
            entries: (0..3)
                .map(|k| (k, Clip::photo(photo.id, Ticks::from_seconds(4))))
                .collect(),
            media: vec![photo],
        });
    }

    fn millis(i: &Inner) -> Vec<i64> {
        let ms = |t: Ticks| (t.as_seconds_f64() * 1000.0).round() as i64;
        i.project.clips.iter().map(|c| ms(c.duration())).collect()
    }

    #[test]
    fn typed_seconds_are_exact_hundredths() {
        assert_eq!(exact(3.3), Ticks::from_millis(3_300));
        assert_eq!(exact(0.07), Ticks::from_millis(70));
        assert_eq!(exact(-1.0), Ticks::ZERO);
    }

    #[test]
    fn a_typed_duration_goes_to_the_clip_it_was_typed_for() {
        let env = crate::test_support::env();
        let c = env.editor();
        photos(&mut c.inner.borrow_mut());
        let state = env.window.global::<EditorState>();
        state.invoke_clip_pressed(0, false, false);
        state.invoke_duration_typing(DurationKind::Photo, 7.25);
        assert_eq!(millis(&c.inner.borrow()), [4_000; 3], "not applied yet");
        // Clicking the next clip leaves the field.
        state.invoke_clip_pressed(1, false, false);
        state.invoke_duration_finish();
        assert_eq!(millis(&c.inner.borrow()), [7_250, 4_000, 4_000]);
        c.inner.borrow_mut().undo();
        assert_eq!(millis(&c.inner.borrow()), [4_000; 3], "one undo step");
        // Selected some other way: the typed time is dropped, not misapplied.
        state.invoke_duration_typing(DurationKind::Photo, 9.0);
        c.inner.borrow_mut().select_all();
        state.invoke_duration_finish();
        assert_eq!(millis(&c.inner.borrow()), [4_000; 3]);
    }

    #[test]
    fn a_step_in_another_field_keeps_what_was_typed() {
        let env = crate::test_support::env();
        let c = env.editor();
        photos(&mut c.inner.borrow_mut());
        let state = env.window.global::<EditorState>();
        state.invoke_duration_typing(DurationKind::MusicFadeIn, 2.0);
        state.invoke_duration_commit(DurationKind::MusicFadeOut, 5.5);
        {
            let music = &c.inner.borrow().project.music;
            assert_eq!(music.fade_in, Ticks::from_seconds(2));
            assert_eq!(music.fade_out, Ticks::from_millis(5_500));
        }
        assert_eq!(state.get_duration_reset(), 1);
        assert_eq!(state.get_duration_reset_kind(), DurationKind::MusicFadeIn);
        // Enter in the same field: its typed value is the committed one.
        state.invoke_clip_pressed(0, false, false);
        state.invoke_duration_typing(DurationKind::Photo, 3.0);
        state.invoke_duration_commit(DurationKind::Photo, 6.0);
        state.invoke_duration_finish();
        assert_eq!(millis(&c.inner.borrow()), [6_000, 4_000, 4_000]);
    }

    /// The real window: typing, Enter, leaving, arrows, Escape, nonsense.
    #[test]
    fn the_photo_duration_field_takes_exact_values() {
        let env = crate::test_support::env();
        let w = &env.window;
        w.window().set_size(slint::LogicalSize::new(1400.0, 1000.0));
        w.show().unwrap();
        let c = env.editor();
        photos(&mut c.inner.borrow_mut());
        w.global::<EditorState>()
            .invoke_clip_pressed(0, false, false);
        w.global::<crate::ui::InspectorSections>()
            .set_duration(true);
        let tick =
            || i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(500));
        tick();
        let field = || {
            ElementHandle::find_by_accessible_label(w, "Photo duration, seconds")
                .find(|e| e.accessible_role() == Some(AccessibleRole::TextInput))
                .expect("duration field")
        };
        let shown = || field().accessible_value().unwrap().to_string();
        let key = |text: SharedString| {
            w.window()
                .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
            w.window().dispatch_event(WindowEvent::KeyReleased { text });
            tick();
        };
        let retype = |text: &str| {
            field().set_accessible_value(text);
            tick();
        };
        let (pos, size) = (field().absolute_position(), field().size());
        let position =
            slint::LogicalPosition::new(pos.x + size.width * 0.4, pos.y + size.height / 2.0);
        let button = slint::platform::PointerEventButton::Left;
        w.window()
            .dispatch_event(WindowEvent::PointerPressed { position, button });
        w.window()
            .dispatch_event(WindowEvent::PointerReleased { position, button });
        tick();
        assert_eq!(shown(), "4");

        retype("3,25");
        key(Key::Return.into());
        assert_eq!(millis(&c.inner.borrow())[0], 3_250, "Enter, decimal comma");
        assert_eq!(shown(), "3.25");
        key(Key::UpArrow.into());
        assert_eq!(millis(&c.inner.borrow())[0], 3_750, "one step up");
        // Nothing typed: the shortcut undoes the project's last edit.
        let control = SharedString::from(Key::Control);
        w.window().dispatch_event(WindowEvent::KeyPressed {
            text: control.clone(),
        });
        key("z".into());
        assert_eq!(millis(&c.inner.borrow())[0], 3_250, "undo");
        key("y".into());
        assert_eq!(millis(&c.inner.borrow())[0], 3_750, "redo");
        w.window()
            .dispatch_event(WindowEvent::KeyReleased { text: control });
        // Typed for one clip, then another of the same length is selected
        // without the field losing the focus: it forgets what was typed.
        w.global::<EditorState>()
            .invoke_clip_pressed(1, false, false);
        tick();
        retype("8");
        w.global::<EditorState>()
            .invoke_clip_pressed(2, false, false);
        tick();
        assert_eq!(shown(), "4");
        key(Key::Return.into());
        assert_eq!(millis(&c.inner.borrow()), [3_750, 8_000, 4_000]);
        c.inner.borrow_mut().undo();
        w.global::<EditorState>()
            .invoke_clip_pressed(0, false, false);
        tick();
        retype("abc");
        key(Key::Return.into());
        assert_eq!(shown(), "3.75", "not a time: the old value");
        retype("9");
        key(Key::Escape.into());
        assert_eq!(shown(), "3.75", "Escape");
        assert_eq!(millis(&c.inner.borrow())[0], 3_750);
        retype("5000");
        key(Key::Return.into());
        assert_eq!(millis(&c.inner.borrow())[0], 600_000, "the longest");
        retype("6.5");
        key(Key::Tab.into());
        assert_eq!(millis(&c.inner.borrow())[0], 6_500, "leaving the field");
        assert_eq!(
            millis(&c.inner.borrow())[1],
            4_000,
            "only the selected clip"
        );
    }
}
