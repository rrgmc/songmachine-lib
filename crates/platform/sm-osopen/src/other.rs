//! Everywhere but Windows: the target is one ordinary argument.

use std::ffi::OsStr;
use std::process::Command;

/// Adds the target to `command`. Reached with a Windows-shaped command only from tests: the
/// Windows arm of `command_for` is `cfg!(windows)`, which is what lets its shape be asserted from a
/// Linux or macOS test run.
pub(super) fn finish(command: &mut Command, quoted: &OsStr) {
    command.arg(quoted);
}

#[cfg(test)]
mod tests {
    use std::ffi::OsStr;

    use crate::command_for;
    use crate::tests::args_of;

    #[test]
    fn a_url_is_handed_over_whole() {
        let args = args_of(&command_for(OsStr::new("http://127.0.0.1:8080/")).unwrap());
        assert!(
            args.iter().any(|arg| arg == "http://127.0.0.1:8080/"),
            "{args:?}"
        );
    }
}
