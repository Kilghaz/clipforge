//! Window frame details the OS draws: the title bar follows the app's dark
//! theme (ADR-0009) instead of the system theme, so a light Windows or
//! macOS setting does not put a white title bar over the dark app.

use i_slint_backend_winit::WinitWindowAccessor;

/// Call after the window is shown (the OS window exists from then on).
pub(crate) fn dark_title_bar(window: &slint::Window) {
    let applied = window.with_winit_window(|w| w.set_theme(Some(winit::window::Theme::Dark)));
    if applied.is_none() {
        tracing::debug!("no winit window; title bar keeps the system theme");
    }
}

fn raw_handle(window: &slint::Window) -> Option<winit::raw_window_handle::RawWindowHandle> {
    use winit::raw_window_handle::HasWindowHandle;
    window
        .with_winit_window(|w| w.window_handle().ok().map(|h| h.as_raw()))
        .flatten()
}

/// Keeps a tool window (Settings, Projects) above the main window without
/// floating over other apps. Call after showing it.
pub(crate) fn keep_above_main(child: &slint::Window, main: &slint::Window) {
    if let (Some(c), Some(m)) = (raw_handle(child), raw_handle(main))
        && !clipforge_platform::window::keep_above(c, m)
    {
        tracing::debug!("tool window not attached to the main window");
    }
}

/// Call before hiding a tool window (see `keep_above_main`).
pub(crate) fn release_from_main(child: &slint::Window, main: &slint::Window) {
    if let (Some(c), Some(m)) = (raw_handle(child), raw_handle(main)) {
        clipforge_platform::window::release(c, m);
    }
}
