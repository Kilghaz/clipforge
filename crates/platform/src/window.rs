//! Tool windows (Settings, Projects) that stay above the main window
//! without floating over other apps: an owned window on Windows, a child
//! window on macOS. Takes raw window handles, so this crate needs no UI
//! toolkit.

use raw_window_handle::RawWindowHandle;

/// Keeps `child` above `parent` (and, on macOS, moving with it). Call
/// after both windows exist and whenever `child` is shown again. Returns
/// whether the platform supports it for these handles.
#[must_use]
pub fn keep_above(child: RawWindowHandle, parent: RawWindowHandle) -> bool {
    match (child, parent) {
        #[cfg(target_os = "macos")]
        (RawWindowHandle::AppKit(c), RawWindowHandle::AppKit(p)) => {
            macos::set_child(c.ns_view.as_ptr(), p.ns_view.as_ptr(), true)
        }
        #[cfg(all(windows, target_pointer_width = "64"))]
        (RawWindowHandle::Win32(c), RawWindowHandle::Win32(p)) => {
            win::set_owner(c.hwnd.get(), p.hwnd.get())
        }
        _ => {
            let _ = (child, parent);
            false
        }
    }
}

/// Undoes [`keep_above`] before `child` is hidden. On macOS an attached
/// child window would otherwise come back when the main window is
/// brought to the front. Nothing to do on Windows.
pub fn release(child: RawWindowHandle, parent: RawWindowHandle) {
    match (child, parent) {
        #[cfg(target_os = "macos")]
        (RawWindowHandle::AppKit(c), RawWindowHandle::AppKit(p)) => {
            let _ = macos::set_child(c.ns_view.as_ptr(), p.ns_view.as_ptr(), false);
        }
        _ => {
            let _ = (child, parent);
        }
    }
}

#[cfg(target_os = "macos")]
#[allow(unsafe_code)]
mod macos {
    use std::ffi::c_void;

    use objc2::msg_send;
    use objc2::runtime::AnyObject;

    /// NSWindowAbove.
    const ABOVE: isize = 1;

    pub(super) fn set_child(
        child_view: *mut c_void,
        parent_view: *mut c_void,
        attach: bool,
    ) -> bool {
        if child_view.is_null() || parent_view.is_null() {
            return false;
        }
        // SAFETY: both pointers are NSViews taken from live winit windows
        // (raw window handles) and this runs on the main thread, where the
        // UI toolkit calls us. `window` returns the view's NSWindow or nil;
        // both are checked before use. `addChildWindow:ordered:` and
        // `removeChildWindow:` take an NSWindow and an NSInteger and return
        // void, matching the declared types.
        unsafe {
            let child_view = &*child_view.cast::<AnyObject>();
            let parent_view = &*parent_view.cast::<AnyObject>();
            let child: *mut AnyObject = msg_send![child_view, window];
            let parent: *mut AnyObject = msg_send![parent_view, window];
            if child.is_null() || parent.is_null() {
                return false;
            }
            let (child, parent) = (&*child, &*parent);
            if attach {
                let _: () = msg_send![parent, addChildWindow: child, ordered: ABOVE];
            } else {
                let _: () = msg_send![parent, removeChildWindow: child];
            }
        }
        true
    }
}

#[cfg(all(windows, target_pointer_width = "64"))]
#[allow(unsafe_code)]
mod win {
    use windows_sys::Win32::UI::WindowsAndMessaging::{GWLP_HWNDPARENT, SetWindowLongPtrW};

    pub(super) fn set_owner(child: isize, parent: isize) -> bool {
        // SAFETY: both values are HWNDs of live windows from winit's raw
        // window handles, used on the UI thread. GWLP_HWNDPARENT sets the
        // owner of a top-level window: it stays above its owner, hides
        // with it when minimised, and is not a child (it keeps its own
        // frame and position).
        unsafe {
            SetWindowLongPtrW(child, GWLP_HWNDPARENT, parent);
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::num::NonZeroU32;

    #[test]
    fn unknown_handle_kinds_are_refused_quietly() {
        let xlib = |w: u32| {
            RawWindowHandle::Xcb(raw_window_handle::XcbWindowHandle::new(
                NonZeroU32::new(w).unwrap(),
            ))
        };
        assert!(!keep_above(xlib(1), xlib(2)));
        release(xlib(1), xlib(2));
    }
}
