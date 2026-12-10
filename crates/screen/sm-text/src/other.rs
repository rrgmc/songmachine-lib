//! Everywhere but Android: the app's own `assets` are beside the executable.

use std::path::{Path, PathBuf};

/// The folder holding the app's own `assets`: on iOS and desktop, beside the executable.
pub(crate) fn bundled_root() -> Option<PathBuf> {
    std::env::current_exe()
        .ok()?
        .parent()
        .map(Path::to_path_buf)
}
