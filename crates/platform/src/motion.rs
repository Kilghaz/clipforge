//! Whether the user asked the system to reduce motion (macOS "Reduce
//! motion", Windows "Animation effects" off). The UI then drops its
//! transitions (docs/ux/DESIGN.md §2).

/// `true` when the system setting asks for less motion; `false` when it
/// does not or cannot be read.
#[must_use]
pub fn reduce_motion() -> bool {
    imp::reduce_motion()
}

#[cfg(target_os = "macos")]
#[allow(unsafe_code)]
mod imp {
    use objc2::msg_send;
    use objc2::runtime::{AnyClass, AnyObject, Bool};

    pub(super) fn reduce_motion() -> bool {
        // Looked up, not `class!`: without AppKit loaded (tests) there is
        // no NSWorkspace, and that must not panic.
        let Some(workspace_class) = AnyClass::get("NSWorkspace") else {
            return false;
        };
        // SAFETY: `sharedWorkspace` is a class method returning the shared
        // NSWorkspace (never nil in a running app);
        // `accessibilityDisplayShouldReduceMotion` is a read-only BOOL
        // property (macOS 10.12+). Both match the declared return types;
        // the null check covers an unexpected nil.
        unsafe {
            let ws: *mut AnyObject = msg_send![workspace_class, sharedWorkspace];
            if ws.is_null() {
                return false;
            }
            let reduce: Bool = msg_send![&*ws, accessibilityDisplayShouldReduceMotion];
            reduce.as_bool()
        }
    }
}

#[cfg(windows)]
#[allow(unsafe_code)]
mod imp {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        SPI_GETCLIENTAREAANIMATION, SystemParametersInfoW,
    };

    pub(super) fn reduce_motion() -> bool {
        let mut enabled: i32 = 1;
        // SAFETY: SPI_GETCLIENTAREAANIMATION writes one BOOL (i32) to the
        // pointer we pass, which points at a live local of that type; no
        // other parameters are used.
        let ok = unsafe {
            SystemParametersInfoW(
                SPI_GETCLIENTAREAANIMATION,
                0,
                std::ptr::addr_of_mut!(enabled).cast(),
                0,
            )
        };
        ok != 0 && enabled == 0
    }
}

#[cfg(not(any(target_os = "macos", windows)))]
mod imp {
    pub(super) fn reduce_motion() -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn reading_the_setting_never_fails() {
        // The value depends on the machine; it must simply be readable.
        let _ = super::reduce_motion();
    }
}
