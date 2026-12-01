//! Framing (focus point) entry points of the editor, #26: the clip menu and
//! the inspector open the focus point window of a single photo clip.
//! Part of `editor_ui`; works on the same `Inner` state.

use clipforge_core::{ClipSource, MediaId};
use slint::ComponentHandle;

use super::Inner;
use crate::ui::EditorState;

impl Inner {
    /// The photo behind the clip at `index`, if it is a single photo clip.
    fn photo_of(&self, index: usize) -> Option<MediaId> {
        let clip = self.project.clips.get(index)?;
        matches!(clip.source, ClipSource::Photo { .. }).then_some(clip.media)
    }

    /// Clip menu "Focus point…": the clicked clip, whatever is selected.
    pub(super) fn focus_menu_clip(&self) {
        let Some(w) = self.state() else { return };
        let index = w.global::<EditorState>().get_menu_clip_index();
        let Some(id) = usize::try_from(index).ok().and_then(|i| self.photo_of(i)) else {
            return;
        };
        self.open_focus_for(id);
    }

    /// Inspector "Focus point…": the one selected photo clip.
    pub(super) fn focus_selected_clip(&self) {
        let Some(id) = self.single_selected_photo() else {
            return;
        };
        self.open_focus_for(id);
    }

    /// Menu state for the clip at `index` (the clicked one, not the
    /// selection): (single photo or video clip, and it is a photo).
    pub(super) fn menu_clip_focus(&self, index: i32) -> (bool, bool) {
        let clip = usize::try_from(index)
            .ok()
            .and_then(|i| self.project.clips.get(i));
        match clip.map(|c| &c.source) {
            Some(ClipSource::Photo { .. }) => (true, true),
            Some(ClipSource::Video { .. }) => (true, false),
            _ => (false, false),
        }
    }

    /// Shows or hides the inspector's "Focus point…" button.
    pub(super) fn sync_framing(&self) {
        let Some(w) = self.state() else { return };
        w.global::<EditorState>()
            .set_can_focus_single(self.single_selected_photo().is_some());
    }

    fn single_selected_photo(&self) -> Option<MediaId> {
        match self.targets().as_slice() {
            [i] => self.photo_of(*i),
            _ => None,
        }
    }

    fn open_focus_for(&self, id: MediaId) {
        if let Some(open) = &self.open_focus {
            open(id);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use clipforge_core::MediaId;

    use super::*;
    use crate::test_support::{TestEnv, env};
    use crate::ui::EditorState;

    /// Editor with `names` on the timeline and a hook recording opened ids.
    fn setup(
        env: &TestEnv,
        names: &[&str],
    ) -> (
        crate::editor_ui::EditorController,
        Vec<MediaId>,
        Rc<RefCell<Vec<MediaId>>>,
    ) {
        let ids = env.import(names, None);
        let c = env.editor();
        let opened = Rc::new(RefCell::new(Vec::new()));
        let o = Rc::clone(&opened);
        c.connect_open_focus(Rc::new(move |id| o.borrow_mut().push(id)));
        c.add_media_handle()(ids.clone());
        env.run_jobs();
        (c, ids, opened)
    }

    /// The test environment has no ffmpeg, so videos cannot be probed and
    /// added: turn clip `index` into a trimmed video clip instead.
    fn make_video(i: &mut crate::editor_ui::Inner, index: usize) {
        i.project.clips[index].source = ClipSource::Video {
            in_point: clipforge_core::Ticks::ZERO,
            out_point: clipforge_core::Ticks::from_seconds(2),
        };
    }

    fn state(env: &TestEnv) -> EditorState<'_> {
        env.window.global::<EditorState>()
    }

    #[test]
    fn clip_menu_offers_focus_for_a_single_photo() {
        let e = env();
        let (c, _, _) = setup(&e, &["photo_landscape.jpg"]);
        c.inner.borrow_mut().clip_context(0);
        assert!(state(&e).get_menu_clip_single_media());
        assert!(state(&e).get_menu_clip_can_focus());
    }

    #[test]
    fn clip_menu_shows_focus_disabled_for_a_video() {
        let e = env();
        let (c, _, _) = setup(&e, &["photo_landscape.jpg"]);
        make_video(&mut c.inner.borrow_mut(), 0);
        c.inner.borrow_mut().clip_context(0);
        assert!(state(&e).get_menu_clip_single_media());
        assert!(!state(&e).get_menu_clip_can_focus());
    }

    #[test]
    fn clip_menu_hides_focus_for_collages_and_titles() {
        let e = env();
        let (c, ids, _) = setup(&e, &["photo_landscape.jpg"]);
        {
            let mut i = c.inner.borrow_mut();
            i.add_title(false);
            i.add_as_collage(&[ids[0], ids[0]]);
        }
        e.run_jobs();
        let kinds: Vec<bool> = c
            .inner
            .borrow()
            .project
            .clips
            .iter()
            .map(|c| matches!(c.source, ClipSource::Photo { .. }))
            .collect();
        assert!(kinds.len() >= 3, "photo, title and collage: {kinds:?}");
        assert_eq!(kinds.iter().filter(|p| **p).count(), 1, "one single photo");
        for (idx, photo) in kinds.iter().enumerate() {
            c.inner
                .borrow_mut()
                .clip_context(i32::try_from(idx).unwrap());
            assert_eq!(state(&e).get_menu_clip_single_media(), *photo, "clip {idx}");
            assert_eq!(state(&e).get_menu_clip_can_focus(), *photo, "clip {idx}");
        }
        c.inner.borrow_mut().clip_context(-1);
        assert!(!state(&e).get_menu_clip_single_media());
    }

    #[test]
    fn menu_focus_opens_the_clicked_clip_not_the_selection() {
        let e = env();
        let (c, ids, opened) = setup(&e, &["photo_landscape.jpg", "photo_portrait.png"]);
        let mut i = c.inner.borrow_mut();
        let clips = i.project.clips.clone();
        i.selection.click(&clips, 0, false, false);
        i.selection.click(&clips, 1, false, true);
        assert_eq!(i.selection.ids.len(), 2);
        i.clip_context(1);
        assert_eq!(i.selection.ids.len(), 2, "the selection is kept");
        i.focus_menu_clip();
        assert_eq!(*opened.borrow(), vec![ids[1]]);
    }

    #[test]
    fn inspector_focus_button_needs_exactly_one_photo() {
        let e = env();
        let (c, _, _) = setup(
            &e,
            &[
                "photo_landscape.jpg",
                "photo_portrait.png",
                "photo_square.tif",
            ],
        );
        let mut i = c.inner.borrow_mut();
        make_video(&mut i, 2);
        let clips = i.project.clips.clone();
        i.selection.clear();
        i.sync_framing();
        assert!(!state(&e).get_can_focus_single(), "nothing selected");
        i.selection.click(&clips, 0, false, false);
        i.sync_framing();
        assert!(state(&e).get_can_focus_single(), "one photo");
        i.selection.click(&clips, 1, false, true);
        i.sync_framing();
        assert!(!state(&e).get_can_focus_single(), "two photos");
        i.selection.click(&clips, 2, false, false);
        i.sync_framing();
        assert!(!state(&e).get_can_focus_single(), "a video");
    }

    #[test]
    fn inspector_focus_opens_the_selected_photo() {
        let e = env();
        let (c, ids, opened) = setup(&e, &["photo_landscape.jpg", "photo_portrait.png"]);
        let mut i = c.inner.borrow_mut();
        let clips = i.project.clips.clone();
        i.selection.click(&clips, 1, false, false);
        i.focus_selected_clip();
        assert_eq!(*opened.borrow(), vec![ids[1]]);
    }

    #[test]
    fn fit_inside_stays_after_opening_focus() {
        let e = env();
        let (c, _, opened) = setup(&e, &["photo_landscape.jpg"]);
        let mut i = c.inner.borrow_mut();
        let clips = i.project.clips.clone();
        i.selection.click(&clips, 0, false, false);
        i.apply(clipforge_core::Command::SetFit {
            indices: vec![0],
            fit: clipforge_core::Fit::Contain,
        });
        i.focus_selected_clip();
        assert_eq!(opened.borrow().len(), 1);
        assert_eq!(i.project.clips[0].fit, clipforge_core::Fit::Contain);
    }
}
