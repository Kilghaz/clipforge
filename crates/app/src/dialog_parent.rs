//! Parents a native file dialog to the window that opened it (#22, #23), so
//! the dialog is modal to that window and opens in front of it.

use i_slint_backend_winit::WinitWindowAccessor;
use tracing::warn;

/// `dialog` parented to `window`; unchanged (with a warning) when the window
/// has no winit window, as in headless tests.
pub(crate) fn parented(dialog: rfd::FileDialog, window: &slint::Window) -> rfd::FileDialog {
    // rfd copies the raw handles at once; the modal loop runs outside the
    // closure.
    match window.with_winit_window(|w| dialog.clone().set_parent(w)) {
        Some(d) => d,
        None => {
            warn!("no winit window to parent the file dialog to");
            dialog
        }
    }
}
