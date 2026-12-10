//! Validating and opening linked files inside a configured root folder.
//!
//! [`check`] validates the lexical path without touching the file system so malformed paths are
//! rejected when a container opens. [`open`] and [`open_in`] canonicalize both root and target so
//! symbolic links or junctions cannot escape the configured folder.

use std::fs::File;
use std::path::Path;

/// Longest relative path a linked entry may record, in bytes.
pub const MAX_PATH_BYTES: usize = 1024;

/// Longest single folder or file name in a linked path, in bytes.
pub const MAX_COMPONENT_BYTES: usize = 255;

const DEVICE_NAMES: [&str; 6] = ["CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$"];
const NUMBERED_DEVICES: [&str; 2] = ["COM", "LPT"];

/// Why a linked path was refused.
#[derive(Debug, thiserror::Error)]
pub enum LinkedPathError {
    /// The path is empty.
    #[error("a linked file has no path")]
    Empty,
    /// The path or one of its components exceeds file system limits.
    #[error("the linked path '{0}' is too long")]
    TooLong(String),
    /// The path contains a control character.
    #[error("the linked path {0:?} holds a control character")]
    ControlCharacter(String),
    /// The path contains a backslash.
    #[error("the linked path '{0}' holds a backslash")]
    Backslash(String),
    /// The path contains a colon.
    #[error("the linked path '{0}' holds a colon")]
    Colon(String),
    /// The path starts with `/`.
    #[error("the linked path '{0}' is not relative")]
    Absolute(String),
    /// One component is empty, `.`, or `..`.
    #[error("the linked path '{0}' does not name a file below its folder")]
    BadComponent(String),
    /// One component ends with a dot or space.
    #[error("the linked path '{0}' has a name ending in a dot or a space")]
    TrailingDotOrSpace(String),
    /// One component names a reserved Windows device.
    #[error("the linked path '{0}' names a device")]
    DeviceName(String),
    /// The configured root folder cannot be read.
    #[error("the folder for linked files cannot be read: {0}")]
    RootUnusable(#[source] std::io::Error),
    /// The package's own subfolder does not exist inside the root.
    #[error("the folder for linked files has no folder '{0}'")]
    FolderMissing(String),
    /// The package's own subfolder resolves outside the root.
    #[error("the folder '{0}' leads outside the folder for linked files")]
    FolderOutside(String),
    /// No file exists at the path.
    #[error("the linked file '{0}' is not there")]
    NotFound(String),
    /// The resolved path escapes the root folder.
    #[error("the linked path '{0}' leads outside the folder for linked files")]
    Outside(String),
    /// The resolved path is not a regular file.
    #[error("the linked path '{0}' is not a file")]
    NotAFile(String),
    /// The file exists but could not be opened or inspected.
    #[error("the linked file '{path}' cannot be read: {source}")]
    Io {
        /// The path as recorded in the package.
        path: String,
        /// Underlying OS error.
        #[source]
        source: std::io::Error,
    },
}

/// Validates a linked path lexically without touching the file system.
pub fn check(relative: &str) -> Result<(), LinkedPathError> {
    let named = || relative.to_owned();
    if relative.is_empty() {
        return Err(LinkedPathError::Empty);
    }
    if relative.len() > MAX_PATH_BYTES {
        return Err(LinkedPathError::TooLong(named()));
    }
    if relative.chars().any(char::is_control) {
        return Err(LinkedPathError::ControlCharacter(named()));
    }
    if relative.contains('\\') {
        return Err(LinkedPathError::Backslash(named()));
    }
    if relative.contains(':') {
        return Err(LinkedPathError::Colon(named()));
    }
    if relative.starts_with('/') {
        return Err(LinkedPathError::Absolute(named()));
    }
    for component in relative.split('/') {
        if component.is_empty() || component == "." || component == ".." {
            return Err(LinkedPathError::BadComponent(named()));
        }
        if component.len() > MAX_COMPONENT_BYTES {
            return Err(LinkedPathError::TooLong(named()));
        }
        if component.ends_with(['.', ' ']) {
            return Err(LinkedPathError::TrailingDotOrSpace(named()));
        }
        if is_device_name(component) {
            return Err(LinkedPathError::DeviceName(named()));
        }
    }
    Ok(())
}

fn is_device_name(component: &str) -> bool {
    let stem = component.split('.').next().unwrap_or(component).trim_end();
    if DEVICE_NAMES
        .iter()
        .any(|device| stem.eq_ignore_ascii_case(device))
    {
        return true;
    }
    NUMBERED_DEVICES.iter().any(|family| {
        let mut rest = stem.chars().skip(family.len());
        stem.get(..family.len())
            .is_some_and(|head| head.eq_ignore_ascii_case(family))
            && rest
                .next()
                .is_some_and(|digit| digit.is_ascii_digit() || matches!(digit, '¹' | '²' | '³'))
            && rest.next().is_none()
    })
}

/// A linked file already validated and opened for reading.
#[derive(Debug)]
pub struct LinkedFile {
    file: File,
    len: u64,
}

impl LinkedFile {
    /// File size in bytes.
    #[must_use]
    pub fn len(&self) -> u64 {
        self.len
    }

    /// Whether the file is empty.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Consumes this wrapper and returns the open [`File`].
    #[must_use]
    pub fn into_file(self) -> File {
        self.file
    }
}

/// Opens `relative` below `root` after validating both lexical safety and canonical containment.
pub fn open(root: &Path, relative: &str) -> Result<LinkedFile, LinkedPathError> {
    open_in(root, None, relative)
}

/// Returns the deepest folder shared by all slash-separated `names`, or `None` if they share none.
#[must_use]
pub fn common_folder<'a>(names: impl IntoIterator<Item = &'a str>) -> Option<String> {
    let mut shared: Option<Vec<&'a str>> = None;
    for name in names {
        let mut parts: Vec<&str> = name.split('/').collect();
        parts.pop();
        shared = Some(match shared {
            None => parts,
            Some(held) => held
                .into_iter()
                .zip(parts)
                .take_while(|(a, b)| a == b)
                .map(|(a, _)| a)
                .collect(),
        });
    }
    shared
        .filter(|parts| !parts.is_empty())
        .map(|parts| parts.join("/"))
}

/// Opens `relative` below an optional package-specific `folder` inside `root`.
pub fn open_in(
    root: &Path,
    folder: Option<&str>,
    relative: &str,
) -> Result<LinkedFile, LinkedPathError> {
    let base = match folder {
        None => root.to_path_buf(),
        Some(folder) => {
            check(folder)?;
            let root = root.canonicalize().map_err(LinkedPathError::RootUnusable)?;
            let base = root
                .join(folder)
                .canonicalize()
                .ok()
                .filter(|base| base.is_dir())
                .ok_or_else(|| LinkedPathError::FolderMissing(folder.to_owned()))?;
            if !base.starts_with(&root) {
                return Err(LinkedPathError::FolderOutside(folder.to_owned()));
            }
            base
        }
    };
    open_below(&base, relative)
}

fn open_below(root: &Path, relative: &str) -> Result<LinkedFile, LinkedPathError> {
    check(relative)?;
    let named = || relative.to_owned();
    let failed = |source: std::io::Error| {
        if source.kind() == std::io::ErrorKind::NotFound {
            LinkedPathError::NotFound(named())
        } else {
            LinkedPathError::Io {
                path: named(),
                source,
            }
        }
    };

    let root = root.canonicalize().map_err(LinkedPathError::RootUnusable)?;
    if !root.is_dir() {
        return Err(LinkedPathError::RootUnusable(std::io::Error::new(
            std::io::ErrorKind::NotADirectory,
            "not a folder",
        )));
    }

    let target = root.join(relative).canonicalize().map_err(failed)?;
    if !target.starts_with(&root) {
        return Err(LinkedPathError::Outside(named()));
    }

    let file = File::open(&target).map_err(failed)?;
    let metadata = file.metadata().map_err(failed)?;
    if !metadata.is_file() {
        return Err(LinkedPathError::NotAFile(named()));
    }
    Ok(LinkedFile {
        file,
        len: metadata.len(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_plain_relative_paths() {
        for path in [
            "song.mid",
            "rock/song.mid",
            "A Band/An Album (1999)/01 - Song.mp3",
            "console.mid",
            "com10.mid",
        ] {
            assert!(check(path).is_ok(), "{path} should pass");
        }
    }

    #[test]
    fn rejects_unsafe_linked_paths() {
        assert!(matches!(check(""), Err(LinkedPathError::Empty)));
        assert!(matches!(
            check("/a/b.mid"),
            Err(LinkedPathError::Absolute(_))
        ));
        assert!(matches!(
            check("D:/a/b.mid"),
            Err(LinkedPathError::Colon(_))
        ));
        assert!(matches!(
            check("a\\b.mid"),
            Err(LinkedPathError::Backslash(_))
        ));
        assert!(matches!(
            check("../secret.mid"),
            Err(LinkedPathError::BadComponent(_))
        ));
        assert!(matches!(
            check("nul.mid"),
            Err(LinkedPathError::DeviceName(_))
        ));
        assert!(matches!(
            check("COM¹.mid"),
            Err(LinkedPathError::DeviceName(_))
        ));
        assert!(matches!(
            check("song.mid."),
            Err(LinkedPathError::TrailingDotOrSpace(_))
        ));
        assert!(matches!(
            check("song\0.mid"),
            Err(LinkedPathError::ControlCharacter(_))
        ));
    }

    #[test]
    fn common_folder_finds_deepest_shared_directory() {
        assert_eq!(
            common_folder(["a/b/1.mid", "a/b/2.mid"]).as_deref(),
            Some("a/b")
        );
        assert_eq!(common_folder(["rock/a.mid", "rockabilly/b.mid"]), None);
        assert_eq!(common_folder(["a.mid", "rock/b.mid"]), None);
    }
}
