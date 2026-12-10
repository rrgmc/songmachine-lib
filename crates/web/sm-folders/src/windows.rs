//! Windows-specific folder visibility and drive listing.

use crate::{Folder, Listing};

/// Returns whether Windows file attributes mark a directory entry as hidden or system.
pub(crate) fn is_concealed(entry: &std::fs::DirEntry) -> bool {
    // `DirEntry::metadata` on Windows is answered from the directory entry already read, so it
    // costs no system call and does not follow the symlink `file_type` was careful about.
    use std::os::windows::fs::MetadataExt;
    entry
        .metadata()
        .is_ok_and(|meta| concealed(meta.file_attributes()))
}

/// Whether Windows attributes say a folder is not for browsing.
pub(crate) fn concealed(attributes: u32) -> bool {
    /// `FILE_ATTRIBUTE_HIDDEN`.
    const HIDDEN: u32 = 0x2;
    /// `FILE_ATTRIBUTE_SYSTEM`.
    const SYSTEM: u32 = 0x4;
    attributes & (HIDDEN | SYSTEM) != 0
}

/// The drive list on Windows, probed by drive letter so no platform crate is required.
pub(crate) fn drives() -> Listing {
    let mut listing = Listing::default();
    for letter in b'A'..=b'Z' {
        let root = format!("{}:\\", letter as char);
        if std::fs::metadata(&root).is_err() {
            continue;
        }
        listing.rows.push(Folder {
            name: root.clone(),
            path: root,
        });
    }
    listing.total = listing.rows.len();
    listing
}
