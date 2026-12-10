//! iOS platform glue shared across the SongMachine applications.
//!
//! Covers three pieces that every iOS port needs:
//!
//! - **Container directories** ([`Dirs`], [`publish_dirs`], [`dirs`]): on iOS the native shell
//!   creates the app container's Application Support and Documents directories and hands them down
//!   before `SDL_main` runs (since `directories` returns a macOS path outside the sandbox and
//!   `SDL_main` receives synthetic arguments).
//! - **C FFI boundary helpers** ([`guard`], [`read_c_str`]): every `extern "C"` export in an iOS
//!   `staticlib` shim catches unwinding panics (which would otherwise abort the process silently)
//!   and copies inbound C strings immediately before the Objective-C autorelease pool drains.
//! - **Panic logging** ([`install_panic_logger`]): routes panics with a forced backtrace through
//!   `tracing` so crashes reach the log and console before [`guard`] catches them.
//!
//! Everything here is pure Rust over `std` and `tracing`, so it compiles and is unit-tested on
//! every platform.

use std::ffi::{CStr, c_char};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// The container's directories, once the iOS shell has handed them down.
static DIRS: OnceLock<Dirs> = OnceLock::new();

/// The two container directories an iOS application receives from its native shell.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dirs {
    /// `Library/Application Support/…`: settings, databases, downloaded banks (backed up, not
    /// shown to the user).
    pub support: PathBuf,
    /// `Documents/`: user-visible folder exposed via `UIFileSharingEnabled` in the Files app and
    /// Finder.
    pub documents: PathBuf,
}

/// Records the two directories the iOS app container gives the application.
///
/// Called from the iOS shim's configure export before `SDL_main`. A second call keeps the first
/// pair and logs a warning: the container cannot change within a run.
pub fn publish_dirs(support: impl AsRef<Path>, documents: impl AsRef<Path>) {
    let dirs = Dirs {
        support: support.as_ref().to_path_buf(),
        documents: documents.as_ref().to_path_buf(),
    };
    if DIRS.set(dirs).is_err() {
        tracing::warn!(
            "the container's directories were handed down twice; keeping the first pair"
        );
    }
}

/// Returns the published container directories, or `None` when nothing has published them
/// (on desktops, in unit tests, or if the shell skipped configure).
#[must_use]
pub fn dirs() -> Option<&'static Dirs> {
    DIRS.get()
}

/// Runs `body`, returning `fallback` if it panics.
///
/// An `extern "C"` function aborts the process on an unwinding panic, which looks like the app
/// vanishing. Wrapping the body catches the unwind so the panic hook's report reaches the log
/// first.
pub fn guard<T>(what: &str, fallback: T, body: impl FnOnce() -> T) -> T {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(body)) {
        Ok(value) => value,
        Err(_) => {
            tracing::error!("{what} panicked; see the panic report above");
            fallback
        }
    }
}

/// Copies a nullable C string into an owned `String`, treating `NULL` and whitespace-only strings
/// as `None`.
///
/// Copies immediately so callers do not retain pointers into an Objective-C autorelease pool or a
/// Swift `withCString` buffer. Non-UTF-8 bytes are converted lossily so invalid paths still appear
/// in logs.
///
/// # Safety
///
/// `value` must be `NULL` or a valid NUL-terminated C string alive for the duration of this call.
#[expect(
    unsafe_code,
    reason = "reading a NUL-terminated C string passed across the iOS FFI boundary; null-checked first"
)]
#[must_use]
pub unsafe fn read_c_str(value: *const c_char) -> Option<String> {
    if value.is_null() {
        return None;
    }
    // SAFETY: caller guarantees `value` is a valid NUL-terminated C string for this call.
    let text = unsafe { CStr::from_ptr(value) }
        .to_string_lossy()
        .into_owned();
    (!text.trim().is_empty()).then_some(text)
}

/// Routes panics through `tracing` with a forced backtrace, then chains the previous panic hook.
///
/// `RUST_BACKTRACE` is not set on a phone, so the backtrace is force-captured. Chaining preserves
/// the default stderr hook for Xcode's console and debuggers.
pub fn install_panic_logger() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let message = info
            .payload_as_str()
            .unwrap_or("<non-string panic payload>");
        let location = match info.location() {
            Some(location) => location.to_string(),
            None => "<unknown location>".to_owned(),
        };
        let thread = std::thread::current();
        tracing::error!(
            thread = thread.name().unwrap_or("<unnamed>"),
            location = %location,
            backtrace = %std::backtrace::Backtrace::force_capture(),
            "panic: {message}"
        );
        previous(info);
    }));
}

#[cfg(test)]
mod tests {
    use std::ffi::CString;

    use super::*;

    #[test]
    fn guard_returns_body_value_when_not_panicking() {
        assert_eq!(guard("ok", 1, || 0), 0);
    }

    #[test]
    fn guard_catches_panic_and_returns_fallback() {
        let result = guard("boom", -1, || -> i32 {
            panic!("expected test panic");
        });
        assert_eq!(result, -1);
    }

    #[test]
    #[expect(
        unsafe_code,
        reason = "testing read_c_str with null and valid CString pointers"
    )]
    fn read_c_str_handles_null_blank_and_valid_strings() {
        // SAFETY: null is explicitly allowed.
        assert_eq!(unsafe { read_c_str(std::ptr::null()) }, None);

        let empty = CString::new("").unwrap();
        // SAFETY: valid CString alive for this call.
        assert_eq!(unsafe { read_c_str(empty.as_ptr()) }, None);

        let blank = CString::new("   \t\n ").unwrap();
        // SAFETY: valid CString alive for this call.
        assert_eq!(unsafe { read_c_str(blank.as_ptr()) }, None);

        let valid = CString::new("/var/mobile/Documents").unwrap();
        // SAFETY: valid CString alive for this call.
        assert_eq!(
            unsafe { read_c_str(valid.as_ptr()) }.as_deref(),
            Some("/var/mobile/Documents")
        );
    }

    #[test]
    fn publish_dirs_keeps_first_pair() {
        publish_dirs("/support/first", "/documents/first");
        publish_dirs("/support/second", "/documents/second");
        let got = dirs().expect("dirs published");
        assert_eq!(got.support, Path::new("/support/first"));
        assert_eq!(got.documents, Path::new("/documents/first"));
    }
}
