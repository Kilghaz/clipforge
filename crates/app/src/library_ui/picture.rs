//! The library acting on one given picture: the editor's picture menu for
//! a collage cell (#10). Every action uses the code path of the library's
//! own menu, on that picture only. Part of `library_ui`.

use clipforge_library::TagId;
use slint::{ComponentHandle, ModelRc, VecModel};

use super::focus::can_set_focus;
use super::{Inner, tag_int};
use crate::library_view;
use crate::ui::{LibraryState, Shell, TagView};

impl Inner {
    /// Remembers the picture and fills the menu state for it.
    pub(super) fn prepare_picture(&mut self, id: clipforge_core::MediaId) {
        self.picture = Some(id);
        let Some(w) = self.state() else { return };
        let record = self.library.catalogue().get(id).ok();
        let s = w.global::<LibraryState>();
        s.set_picture_can_focus(record.as_ref().is_some_and(can_set_focus));
        let own: &[TagId] = record.as_ref().map_or(&[], |r| r.organise.tags.as_slice());
        let views: Vec<TagView> = self
            .tags
            .iter()
            .map(|(t, n)| TagView {
                id: tag_int(t.id),
                label: t.label.clone().into(),
                color: i32::from(t.color),
                count: i32::try_from(*n).unwrap_or(i32::MAX),
                filtering: self.view.tags.contains(&t.id),
                state: if own.contains(&t.id) { 2 } else { 0 },
            })
            .collect();
        s.set_picture_tags(ModelRc::new(VecModel::from(views)));
    }

    /// The picture, when it is still in the catalogue.
    fn picture_alive(&self) -> Option<clipforge_core::MediaId> {
        let id = self.picture?;
        self.library.catalogue().get(id).ok().map(|_| id)
    }

    pub(super) fn picture_open_focus(&mut self) {
        if let Some(id) = self.picture_alive() {
            self.open_focus_for(id);
        }
    }

    pub(super) fn picture_rotate(&mut self, turns: i32) {
        if let Some(id) = self.picture_alive() {
            self.rotate_ids(&[id], turns);
        }
    }

    pub(super) fn picture_toggle_tag(&mut self, tag: TagId) {
        if let Some(id) = self.picture_alive() {
            self.toggle_tag_for(&[id], tag);
            self.prepare_picture(id);
        }
    }

    pub(super) fn picture_reveal(&self) {
        if let Some(id) = self.picture_alive() {
            self.reveal_id(id);
        }
    }

    /// Clears search and filters, opens the picture's folder, selects it,
    /// scrolls it into view and shows the library pane.
    pub(super) fn picture_show_in_library(&mut self) {
        let Some(id) = self.picture_alive() else {
            return;
        };
        let Ok(record) = self.library.catalogue().get(id) else {
            return;
        };
        self.view = library_view::view_to_show(&self.view, record.organise.folder);
        let Some(w) = self.state() else { return };
        let s = w.global::<LibraryState>();
        s.set_search_text(slint::SharedString::default());
        s.set_filter_index(0);
        self.refresh();
        if let Some(&index) = self.index_of.get(&id) {
            let before = self.selection.ids.clone();
            self.selection.click(&self.ids, index, false, false);
            self.set_selection_from(&before);
            self.sync_tags();
            self.sync_menu_flags();
            self.reveal_focus();
        }
        w.global::<Shell>().set_library_visible(true);
    }
}
