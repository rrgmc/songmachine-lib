//! Windows: how the `cmd /c start` command takes its target, and keeping its console out of sight.
//! The command's shape is decided in the crate root, where a Linux or macOS test run can see it.

use std::ffi::OsStr;
use std::os::windows::process::CommandExt;
use std::process::Command;

/// Start a child process without giving it a console window of its own.
///
/// Spelled here rather than taken from `windows-sys`, which this crate does not depend on at all —
/// it depends on nothing. Taking a whole crate and a process-creation feature for one `u32` would
/// be a larger change than the number it defines, and would end this crate's only real property.
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Adds the quoted target to `command`, and hides the console `cmd` would open.
pub(super) fn finish(command: &mut Command, quoted: &OsStr) {
    // Verbatim, because `arg` would quote this again by MSVCRT's rules — backslashes
    // doubled, quotes escaped as `\"` — and `cmd` understands neither.
    command.raw_arg(quoted);
    // **`cmd` is a console program, and callers can be GUI-subsystem executables with no console
    // at all**, so without this Windows flashes a black console window on every open. Nothing is
    // lost by hiding it: `start` hands the target to the shell and says nothing.
    command.creation_flags(CREATE_NO_WINDOW);
}

#[cfg(test)]
mod tests {
    use std::ffi::OsStr;

    use crate::command_for;
    use crate::tests::{FILTERED, args_of};

    #[test]
    fn windows_gets_the_empty_title_argument_start_needs() {
        let args = args_of(&command_for(OsStr::new("C:/x/song.kar")).unwrap());
        assert_eq!(args[0], "/c");
        assert_eq!(args[1], "start");
        // Without this, `start` reads the target as the window title and opens nothing.
        assert_eq!(args[2], "");
    }

    /// The regression, asserted where it actually happens: on the *command line* `cmd` will parse,
    /// not on the `argv` Rust never gets to hand over. An assertion that the URL is merely *present*
    /// among the arguments passes against the broken code.
    #[test]
    fn windows_quotes_the_target_so_cmd_cannot_split_it_on_an_ampersand() {
        let args = args_of(&command_for(OsStr::new(FILTERED)).unwrap());
        assert_eq!(args[3], format!("\"{FILTERED}\""));
        assert!(
            !args
                .iter()
                .any(|arg| arg.contains('&') && !arg.starts_with('"')),
            "an ampersand outside quotes is a command separator to cmd: {args:?}"
        );
    }
}
