//! Spawning helper for ffmpeg and ffprobe.

use std::ffi::OsStr;
use std::process::Command;

/// A `std::process::Command` for `program` that opens no console window on
/// Windows (`CREATE_NO_WINDOW`); a plain `Command::new` elsewhere. Every
/// ffmpeg / ffprobe spawn in `media` and `export` goes through this: the app
/// is a GUI process, so without the flag each child flashes a console window.
#[must_use]
pub fn quiet_command(program: impl AsRef<OsStr>) -> Command {
    #[allow(unused_mut)]
    let mut command = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_program_is_kept() {
        assert_eq!(quiet_command("ffprobe").get_program(), "ffprobe");
    }
}
