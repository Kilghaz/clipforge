//! Picture menu of a collage cell (#10): which cell a menu is for, the
//! timeline hit test, and "Remove from collage" for that cell. Part of
//! `editor_ui`; works on the same `Inner` state.

use clipforge_core::Command;
use slint::{ComponentHandle, SharedString};

use super::Inner;
use crate::editor_view::{self, CARD_PICTURE_HEIGHT, CARD_STRIPE_HEIGHT};
use crate::ui::EditorState;

impl Inner {
    /// Inspector: cell `cell` of the selected collage asks for its menu.
    pub(super) fn collage_cell_context(&mut self, cell: i32) {
        let target = self.selected_collage().zip(usize::try_from(cell).ok());
        self.set_menu_cell(target);
    }

    /// Timeline: right-click on clip `index` at (`x`, `y`) px in the card's
    /// own coordinates. The clip menu as before, plus the cell under the
    /// pointer when the clip is a collage and the cell holds a picture.
    pub(super) fn clip_context_at(&mut self, index: i32, x: f32, y: f32) {
        self.clip_context(index);
        let Some(i) = usize::try_from(index)
            .ok()
            .filter(|i| *i < self.project.clips.len())
        else {
            return;
        };
        let Some(collage) = self.project.clips[i].as_collage() else {
            return;
        };
        let Some(width) = self.display_boxes().get(i).map(|b| b.width) else {
            return;
        };
        if width <= 0.0 {
            return;
        }
        let aspect = self.project.settings.aspect.ratio();
        let fx = f64::from(x / width);
        let fy = f64::from((y - CARD_STRIPE_HEIGHT) / CARD_PICTURE_HEIGHT);
        let cell = editor_view::card_cell_at(collage, aspect, fx, fy);
        self.set_menu_cell(cell.map(|c| (i, c)));
    }

    /// Timeline submenu "Remove from collage": the cell the menu was opened
    /// for, even if the selection changed meanwhile.
    pub(super) fn cell_menu_remove(&mut self) {
        let Some((id, cell)) = self.menu_cell.take() else {
            return;
        };
        if let Some(w) = self.state() {
            w.global::<EditorState>().set_menu_cell(-1);
        }
        let Some(index) = self.project.clips.iter().position(|c| c.id == id) else {
            return;
        };
        let Some(collage) = self.project.clips[index].as_collage() else {
            return;
        };
        let project = self.project.clone();
        if let Some(collage) = editor_view::remove_cell(&project, collage, cell) {
            self.apply(Command::SetCollage { index, collage });
            self.preview_dirty = true;
        }
    }

    /// Remembers (clip index, cell) as the menu's target, fills the menu
    /// state and asks the library to prepare its items; `None` or an empty
    /// cell clears it.
    fn set_menu_cell(&mut self, target: Option<(usize, usize)>) {
        let found = target.and_then(|(i, cell)| {
            let clip = self.project.clips.get(i)?;
            let media = *clip.as_collage()?.slots.get(cell)?;
            let name = self.project.media.get(&media).map(|m| m.name.clone());
            Some((clip.id, cell, media, name.unwrap_or_default()))
        });
        self.menu_cell = found.as_ref().map(|(id, cell, ..)| (*id, *cell));
        if let Some(w) = self.state() {
            let s = w.global::<EditorState>();
            match &found {
                Some((_, cell, _, name)) => {
                    s.set_menu_cell(i32::try_from(*cell).unwrap_or(-1));
                    s.set_menu_cell_title(SharedString::from(name.as_str()));
                }
                None => s.set_menu_cell(-1),
            }
        }
        if let (Some((_, _, media, _)), Some(hook)) = (found, self.picture_menu.clone()) {
            hook(media);
        }
    }
}
