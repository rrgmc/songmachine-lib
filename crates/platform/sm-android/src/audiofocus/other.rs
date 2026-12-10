//! Stand-ins for platforms other than Android, where nothing arbitrates audio focus.

use super::Change;

/// No-op off Android.
pub fn report(_change: i32) {}

/// Always returns `None` off Android.
#[must_use]
pub fn take() -> Option<Change> {
    None
}

/// Always returns `true` off Android.
#[must_use]
pub fn request() -> bool {
    true
}

/// No-op off Android.
pub fn abandon() {}
