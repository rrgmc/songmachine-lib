//! Android per-app internal and external storage directories.
//!
//! Queries the published `Activity` (from [`crate::context::publish`]) via JNI:
//!
//! - [`internal_dir`]: `Context.getFilesDir()`, the app's private storage directory.
//! - [`external_dir`]: `Context.getExternalFilesDir(null)` together with the write bit from
//!   `Environment.getExternalStorageState()`. Requires no runtime storage permission on any
//!   Android API level and is reachable via `adb push` or a file manager.
//!
//! Off Android both functions return `None`.

use std::path::PathBuf;

/// The app's external files directory on Android, together with whether shared storage is mounted
/// read-write.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExternalStorage {
    /// Path returned by `Context.getExternalFilesDir(null)`.
    pub path: PathBuf,
    /// `true` when `Environment.getExternalStorageState()` is `"mounted"`.
    pub writable: bool,
}

#[cfg(target_os = "android")]
#[path = "storage/android.rs"]
mod platform;
#[cfg(not(target_os = "android"))]
#[path = "storage/other.rs"]
mod platform;

pub use platform::{external_dir, internal_dir};
