//! Stand-ins for platforms other than Android.

use std::ffi::c_void;

/// No-op off Android; `get_activity` is not called.
pub fn publish(_get_activity: impl FnOnce() -> *mut c_void) {}

/// Always returns an error off Android.
pub fn call_activity_bool(_method: &str) -> Result<bool, String> {
    Err("not running on Android".to_owned())
}

/// Always returns an error off Android.
///
/// # Safety
///
/// Safe to call with any pointers off Android; neither pointer is dereferenced.
#[expect(
    unsafe_code,
    reason = "matches Android's unsafe signature so callers compile identically on all targets"
)]
pub unsafe fn read_jstring(_env: *mut c_void, _string: *mut c_void) -> Result<String, String> {
    Err("not running on Android".to_owned())
}
