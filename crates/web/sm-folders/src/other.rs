//! Non-Windows stand-in for folder visibility and root listing.

use std::path::PathBuf;

use crate::{Ask, Listing, list};

/// Non-Windows platforms filter hidden folders by leading dot only.
pub(crate) fn is_concealed(_entry: &std::fs::DirEntry) -> bool {
    false
}

/// Off Windows there are no drive letters, so the top of the tree is `/`.
pub(crate) fn drives() -> Listing {
    list(&Ask {
        here: Some(PathBuf::from("/")),
        ..Ask::default()
    })
}
