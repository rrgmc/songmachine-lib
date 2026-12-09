//! Android: the sink that hands each line to logcat.

use std::ffi::{CStr, CString, c_char, c_int};

/// `ANDROID_LOG_INFO` from `<android/log.h>`.
///
/// One priority for everything rather than a mapping from `tracing`'s levels: the formatted line
/// already begins with `INFO`/`WARN`/`ERROR`, so encoding it twice would only let the two
/// disagree. `INFO` is chosen because it survives logcat's default filtering.
const ANDROID_LOG_INFO: c_int = 4;

#[expect(
    unsafe_code,
    reason = "declaring liblog's C entry point; there is no safe way to name a foreign function"
)]
unsafe extern "C" {
    /// From `liblog`. Returns the bytes written or a negative errno; there is nowhere useful to
    /// report a logging failure to, so the result is ignored.
    fn __android_log_write(prio: c_int, tag: *const c_char, text: *const c_char) -> c_int;
}

/// Writes one line to the Android log under `tag`, dropping it if it cannot be represented.
#[expect(
    unsafe_code,
    reason = "one FFI call into liblog with two NUL-terminated strings this function owns"
)]
pub fn write_line(tag: &CStr, line: &[u8]) {
    // A trailing `\r` shows up as a stray glyph in logcat, and blank lines are noise.
    let Some(end) = line.iter().rposition(|b| *b != b'\r') else {
        return;
    };
    // An interior NUL cannot go through a C string. Rather than drop the line, cut it there: the
    // beginning of a message is worth more than nothing, and `tracing` output should not contain
    // one anyway.
    let text = match CString::new(&line[..=end]) {
        Ok(text) => text,
        Err(error) => {
            let upto = error.nul_position();
            match CString::new(&error.into_vec()[..upto]) {
                Ok(text) => text,
                Err(_) => return,
            }
        }
    };
    // SAFETY: both pointers are NUL-terminated — `tag` is a `CStr` and `text` a `CString`, and
    // both outlive the call. liblog copies what it needs and retains neither.
    unsafe {
        __android_log_write(ANDROID_LOG_INFO, tag.as_ptr(), text.as_ptr());
    }
}
