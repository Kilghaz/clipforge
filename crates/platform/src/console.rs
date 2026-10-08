//! Console attachment for the Windows release build.
//!
//! Release builds of `clipforge.exe` use the GUI subsystem, so Windows gives
//! them no console and no console window flashes up. When the program is
//! started from `cmd` or PowerShell, [`attach_parent_console`] connects it to
//! that shell's console so `RUST_LOG` output still shows there. The shell does
//! not wait for a GUI program, so the output may interleave with the prompt;
//! that is accepted for diagnostics.

/// Attach to the parent process's console. Returns whether it succeeded.
///
/// Only does something on Windows release builds; everywhere else (and in
/// debug builds, which keep their own console) it does nothing and returns
/// `false`.
#[cfg(all(windows, not(debug_assertions)))]
pub fn attach_parent_console() -> bool {
    use windows_sys::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole};
    #[allow(unsafe_code)]
    // SAFETY: AttachConsole takes a plain process id constant and no pointers;
    // it only changes the console association of this process.
    unsafe {
        AttachConsole(ATTACH_PARENT_PROCESS) != 0
    }
}

/// No-op outside Windows release builds.
#[cfg(not(all(windows, not(debug_assertions))))]
pub fn attach_parent_console() -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(not(all(windows, not(debug_assertions))))]
    #[test]
    fn attaching_is_a_no_op_here() {
        assert!(!attach_parent_console());
    }
}
