//! Stand-ins for platforms other than Android.

use std::path::PathBuf;

use super::ExternalStorage;

/// Always returns `None` off Android.
#[must_use]
pub fn internal_dir() -> Option<PathBuf> {
    None
}

/// Always returns `None` off Android.
#[must_use]
pub fn external_dir() -> Option<ExternalStorage> {
    None
}
