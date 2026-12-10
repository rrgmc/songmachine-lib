//! Android platform glue shared across the SongMachine applications.
//!
//! Covers five pieces that every Android port needs:
//!
//! - [`context`]: capturing the `JavaVM*` from `JNI_OnLoad`, promoting SDL's `Activity` to a global
//!   reference for `ndk-context` (so `cpal` and `midir` can find it), calling no-arg `boolean`
//!   methods on the Activity, and reading `jstring` arguments in native methods.
//! - [`assets`]: parsing the APK's `MANIFEST`, refusing unsafe paths, computing departed files,
//!   and unpacking bundled assets through a caller-supplied opener.
//! - [`audiofocus`]: Android's audio focus policy (`Change`, `Command`, `action`, `Focus`) and the
//!   JNI request/abandon/listener plumbing.
//! - [`storage`]: querying Android's internal (`getFilesDir`) and external (`getExternalFilesDir`)
//!   storage directories through the published Activity.
//! - [`guard`] and [`install_panic_logger`]: catching panics at the C/JNI boundary and routing
//!   panic reports with forced backtraces through `tracing`.
//!
//! Every module compiles on every platform (with no-op stand-ins in `other.rs` off Android), so
//! pure logic and unit tests always run on a desktop `cargo test`.

pub mod assets;
pub mod audiofocus;
pub mod context;
pub mod storage;

/// Runs `body`, returning `fallback` if it panics.
///
/// An `extern "C"` or `extern "system"` function aborts the process on an unwinding panic, which
/// looks like the app vanishing. Wrapping the body catches the unwind so the panic hook's report
/// reaches the log first.
pub fn guard<T>(what: &str, fallback: T, body: impl FnOnce() -> T) -> T {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(body)) {
        Ok(value) => value,
        Err(_) => {
            tracing::error!("{what} panicked; see the panic report above");
            fallback
        }
    }
}

/// Routes panics through `tracing` with a forced backtrace, then chains the previous panic hook.
///
/// On Android `RUST_BACKTRACE` is not set and stderr goes to `/dev/null`, so force-capturing the
/// backtrace and emitting it via `tracing::error!` ensures crashes reach logcat and any installed
/// log tap.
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
    use super::*;

    #[test]
    fn guard_returns_body_value_when_not_panicking() {
        assert_eq!(guard("ok", 1, || 0), 0);
    }

    #[test]
    fn guard_catches_panic_and_returns_fallback() {
        let result = guard("boom", 42, || -> i32 {
            panic!("expected test panic");
        });
        assert_eq!(result, 42);
    }
}
