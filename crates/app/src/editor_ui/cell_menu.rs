//! Picture menu of a collage cell (#10): which cell a menu is for, the
//! timeline hit test, and "Remove from collage" for that cell. Part of
//! `editor_ui`; works on the same `Inner` state.

use clipforge_core::{Command, Quarter};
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

    /// Timeline and inspector cell menus "Rotate left/right": turns only the
    /// cell the menu was opened for by a quarter (`dir` < 0 left, else right);
    /// the library's turn of the picture stays. One undo step.
    pub(super) fn cell_rotate(&mut self, dir: i32) {
        let Some((id, cell)) = self.menu_cell else {
            return;
        };
        let Some(index) = self.project.clips.iter().position(|c| c.id == id) else {
            return;
        };
        let Some(mut collage) = self.project.clips[index].as_collage().cloned() else {
            return;
        };
        if cell >= collage.slots.len() {
            return;
        }
        let mut framing = collage.framing_of(cell);
        framing.turn = if dir < 0 {
            framing.turn.plus(Quarter::Cw270)
        } else {
            framing.turn.plus(Quarter::Cw90)
        };
        collage.set_framing(cell, framing);
        self.apply(Command::SetCollage { index, collage });
        self.preview_dirty = true;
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
            s.set_menu_cell_can_transform(self.can_transform_menu_cell());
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

#[cfg(test)]
mod tests {
    use clipforge_core::Quarter;

    use crate::test_support::env;

    #[test]
    fn rotating_a_cell_turns_only_that_cell_in_one_undo_step() {
        let e = env();
        let ids = e.import(&["photo_landscape.jpg", "photo_landscape.jpg"], None);
        let c = e.editor();
        c.add_media_handle()(ids);
        e.run_jobs();
        let mut i = c.inner.borrow_mut();
        let all: Vec<usize> = (0..i.project.clips.len()).collect();
        let (cmd, _) = crate::editor_view::make_collage(&i.project, &all).unwrap();
        i.apply(cmd);
        let before_media = i.project.media.clone();
        let id = i.project.clips[0].id;
        i.menu_cell = Some((id, 1));
        i.cell_rotate(1);
        let col = i.project.clips[0].as_collage().unwrap().clone();
        assert_eq!(col.framing_of(1).turn, Quarter::Cw90);
        assert_eq!(
            col.framing_of(0).turn,
            Quarter::None,
            "other cell untouched"
        );
        assert_eq!(i.project.media, before_media, "library turn unchanged");
        i.cell_rotate(-1);
        i.cell_rotate(-1);
        let col = i.project.clips[0].as_collage().unwrap().clone();
        assert_eq!(col.framing_of(1).turn, Quarter::Cw270);
        i.undo();
        i.undo();
        i.undo();
        let col = i.project.clips[0].as_collage().unwrap().clone();
        assert!(col.framing.is_empty(), "three rotations, three undos");
    }
}
