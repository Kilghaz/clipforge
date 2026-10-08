//! The snapping setting: app-wide, shared by toolbar, menu and the S key.
//! Part of `editor_ui`; works on the same `Inner` state.

use slint::ComponentHandle;

use super::Inner;
use crate::ui::EditorState;

impl Inner {
    /// Sets `snapping`, mirrors it to `EditorState.snapping`, calls the saved hook.
    pub(super) fn set_snapping(&mut self, on: bool) {
        self.snapping = on;
        if let Some(w) = self.state() {
            w.global::<EditorState>().set_snapping(on);
        }
        if let Some(hook) = self.snapping_hook.clone() {
            hook(on);
        }
    }

    /// The snap guide at strip x (px), or none.
    #[allow(dead_code)] // used by ST-22
    pub(super) fn show_snap_guide(&self, x: Option<f32>) {
        if let Some(w) = self.state() {
            w.global::<EditorState>()
                .set_snap_guide_x(x.unwrap_or(-1.0));
        }
    }
}
