//! macOS cloud storage shortcuts (`iCloud Drive` and `~/Library/CloudStorage/*`).

use std::path::{Path, PathBuf};

use crate::{Place, PlaceName};

/// The cloud folders under a macOS home: iCloud Drive, then each storage provider's folder by name.
///
/// A folder that is absent is a shortcut that is not drawn.
pub(crate) fn cloud_places(home: &Path) -> Vec<Place> {
    let library = home.join("Library");
    let mut places = Vec::new();

    let icloud = library.join("Mobile Documents").join("com~apple~CloudDocs");
    if icloud.is_dir() {
        places.push(Place {
            name: PlaceName::ICloudDrive,
            path: icloud.display().to_string(),
        });
    }

    let mut providers: Vec<(String, PathBuf)> = std::fs::read_dir(library.join("CloudStorage"))
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .map(|entry| {
            (
                entry.file_name().to_string_lossy().into_owned(),
                entry.path(),
            )
        })
        .filter(|(name, _)| !name.starts_with('.'))
        .collect();
    providers.sort_by_key(|(name, _)| name.to_lowercase());
    places.extend(providers.into_iter().map(|(name, path)| Place {
        name: PlaceName::Named(name),
        path: path.display().to_string(),
    }));
    places
}
