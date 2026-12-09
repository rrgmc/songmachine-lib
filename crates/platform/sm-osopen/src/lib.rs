//! Handing a file or a URL to whatever the operating system uses for it.
//!
//! Best-effort by nature. A machine with no default browser, no file manager, or no `xdg-open` at
//! all is a normal thing and not a reason for an application to refuse to start, so this returns
//! the failure and never decides what to do about it: a tool can log it and carry on, and an
//! application can show it on screen.

use std::ffi::{OsStr, OsString};
use std::path::Path;
use std::process::Command;

// What only Windows compiles is a file of its own, so platform-aware checks can tell when it
// changes.
#[cfg(windows)]
#[path = "windows.rs"]
mod shell;
#[cfg(not(windows))]
#[path = "other.rs"]
mod shell;

/// Hands a path to the platform's opener.
///
/// A file lands in whatever is registered for its extension; a **directory** opens in the file
/// manager, which all three desktop platforms do without being asked differently.
pub fn open(path: &Path) -> std::io::Result<()> {
    run(command_for(path.as_os_str())?)
}

/// Hands a URL to the platform's browser.
pub fn open_url(url: &str) -> std::io::Result<()> {
    run(command_for(OsStr::new(url))?)
}

fn run(mut command: Command) -> std::io::Result<()> {
    // **The opener's own name, because "No such file or directory" names nothing.** This crate is
    // the only place that knows which program was going to run, and its absence is the ordinary
    // failure on Linux: `xdg-open` comes from `xdg-utils`, which a box with no desktop environment
    // has no reason to carry. Every caller prints this error beside the address it could not open,
    // so what the reader gets is the package to install rather than an errno they must place.
    let program = command.get_program().to_string_lossy().into_owned();
    let status = command.status().map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            std::io::Error::new(
                std::io::ErrorKind::NotFound,
                format!("{program} is not installed"),
            )
        } else {
            error
        }
    })?;
    if !status.success() {
        return Err(std::io::Error::other(format!(
            "the system opener exited with {status}"
        )));
    }
    Ok(())
}

/// The command that would be run. Split out so it can be asserted without launching anything.
///
/// On macOS and Linux the target is one argument and there is nothing else to say: `open` and
/// `xdg-open` are ordinary programs, and an argument reaches them as it was written.
///
/// **Windows is not that.** There is no `argv` on Windows: `Command` flattens its arguments into
/// one command-line string, quoting an argument only when it is empty or holds a space or a tab,
/// and `cmd.exe` then re-parses that string with rules of its own in which `&` separates commands.
/// A percent-encoded URL holds no space, so it would go across bare and `cmd` would cut it at the
/// first `&`, and the same happens for a file name with an `&` and no space beside it.
///
/// So the target is quoted **for `cmd`'s parser** by [`cmd_quoted`] and written verbatim with
/// `raw_arg`, which is the only way to decide what that parser sees. The empty `""` before it is
/// still the window title `start` insists on, and is what stops `start` reading the quoted target as
/// one.
fn command_for(target: &OsStr) -> std::io::Result<Command> {
    if cfg!(target_os = "windows") {
        let quoted = cmd_quoted(target)?;
        let mut command = Command::new("cmd");
        command.args(["/c", "start", ""]);
        // On Windows verbatim and with no console window (`windows.rs`); elsewhere, where only a
        // test reaches this arm, an ordinary argument (`other.rs`).
        shell::finish(&mut command, &quoted);
        Ok(command)
    } else if cfg!(target_os = "macos") {
        let mut command = Command::new("open");
        command.arg(target);
        Ok(command)
    } else {
        // **iOS and Android match this arm and have no `xdg-open`**, and so does a Linux box with
        // no desktop. Neither is special-cased here: a caller that should not offer the route
        // decides that for itself, and a caller that offers it anyway gets the honest `NotFound`
        // back rather than a guess made in this file about a platform it cannot see.
        let mut command = Command::new("xdg-open");
        command.arg(target);
        Ok(command)
    }
}

/// The target as `cmd.exe` has to be given it: wrapped in double quotes.
///
/// Quotes are the whole mechanism, and they are enough for the metacharacters that matter —
/// `&`, `|`, `<`, `>`, `^`, `(` and `)` are all inert between them.
///
/// **A target holding a `"` is refused rather than mangled**, because a `cmd` command line has no
/// escape for one: `\"` is MSVCRT's convention and `cmd` does not read it, and `""` inside quotes
/// means different things in different builds of the shell.
///
/// The one thing quoting does **not** stop is `%VAR%` expansion, and it is left alone deliberately:
/// there is no escape for `%` on a `cmd` command line either, `cmd` leaves a `%` alone unless it
/// brackets a variable that exists, and the `%` in a URL is percent-encoding (`%20`, `%2F`) which
/// never does.
fn cmd_quoted(target: &OsStr) -> std::io::Result<OsString> {
    if target.as_encoded_bytes().contains(&b'"') {
        return Err(std::io::Error::other(format!(
            "cannot open {}: a double quote cannot be passed through the Windows shell",
            target.to_string_lossy()
        )));
    }
    let mut quoted = OsString::with_capacity(target.len() + 2);
    quoted.push("\"");
    quoted.push(target);
    quoted.push("\"");
    Ok(quoted)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A filtered URL with several parameters and no spaces: the exact shape `cmd.exe` cuts at the
    /// first `&` if not quoted.
    pub(crate) const FILTERED: &str =
        "http://127.0.0.1:8080/songs?suitability=8-10&initial=Q&offset=200";

    /// **An opener that is not installed says which one**, because the caller prints this error and
    /// `No such file or directory (os error 2)` tells a reader nothing they can act on.
    #[test]
    fn a_missing_opener_names_itself() {
        let error = run(Command::new("sm-no-such-opener")).expect_err("no such program");
        assert_eq!(error.kind(), std::io::ErrorKind::NotFound);
        assert!(
            error.to_string().contains("sm-no-such-opener"),
            "the message should name the program, got: {error}"
        );
    }

    pub(crate) fn args_of(command: &Command) -> Vec<String> {
        command
            .get_args()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect()
    }

    #[test]
    fn a_target_is_quoted_for_the_windows_shell() {
        assert_eq!(
            cmd_quoted(OsStr::new(FILTERED)).unwrap().to_string_lossy(),
            format!("\"{FILTERED}\"")
        );
    }

    #[test]
    fn a_file_name_with_an_ampersand_and_no_space_is_quoted_too() {
        assert_eq!(
            cmd_quoted(OsStr::new("C:/x/Simon&Garfunkel-Sound_of_Silence.kar"))
                .unwrap()
                .to_string_lossy(),
            "\"C:/x/Simon&Garfunkel-Sound_of_Silence.kar\""
        );
    }

    #[test]
    fn a_target_holding_a_quote_is_refused_rather_than_mangled() {
        let error = cmd_quoted(OsStr::new("C:/x/a\"b.kar")).unwrap_err();
        assert!(error.to_string().contains("double quote"), "{error}");
    }

    #[test]
    fn the_target_is_a_separate_argument_not_part_of_a_command_line() {
        let args = args_of(&command_for(OsStr::new("/x/a song & more.kar")).unwrap());
        assert!(
            args.iter().any(|arg| arg.contains("/x/a song & more.kar")),
            "{args:?}"
        );
    }

    // The tests of one platform's half are in `windows.rs` and `other.rs`.
}
