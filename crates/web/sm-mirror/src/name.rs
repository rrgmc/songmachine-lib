//! Which relative names a manifest may carry.

use std::path::{Path, PathBuf};

/// Whether `name` is a relative file name that stays inside the folder it is joined to.
///
/// A valid name is non-empty and made of `/`-separated parts, none of them empty, `.` or `..`.
/// It does not start with `/`, and it holds no `\`, no `:` (a Windows drive or stream) and no
/// control character. Its first part does not start with [`crate::TEMP_PREFIX`].
#[must_use]
pub fn is_valid_name(name: &str) -> bool {
    if name.is_empty() || name.starts_with('/') || name.starts_with(crate::TEMP_PREFIX) {
        return false;
    }
    if name
        .chars()
        .any(|c| c == '\\' || c == ':' || c.is_control())
    {
        return false;
    }
    name.split('/')
        .all(|part| !part.is_empty() && part != "." && part != "..")
}

/// `name` joined under `dir`, part by part. The caller has checked it with [`is_valid_name`].
pub(crate) fn join(dir: &Path, name: &str) -> PathBuf {
    let mut path = dir.to_path_buf();
    path.extend(name.split('/'));
    path
}

#[cfg(test)]
mod tests {
    use super::is_valid_name;

    #[test]
    fn plain_and_nested_names_are_valid() {
        assert!(is_valid_name("a.zip"));
        assert!(is_valid_name("packs/b c.zip"));
        assert!(is_valid_name(".hidden"));
    }

    #[test]
    fn names_that_leave_the_folder_are_not() {
        for name in [
            "",
            "/etc/passwd",
            "../a",
            "a/../../b",
            "a/./b",
            "a//b",
            "a/",
            "a\\b",
            "..\\a",
            "D:/a",
            "D:a",
            "a\0b",
            ".sm-mirror-1.part",
        ] {
            assert!(!is_valid_name(name), "{name:?} should be refused");
        }
    }
}
