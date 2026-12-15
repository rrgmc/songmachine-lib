//! The list of files a folder holds, by name, size and checksum.

use std::fs::File;
use std::io::{self, Read};
use std::path::Path;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::name::is_valid_name;

/// Every file under a folder, sorted by name.
///
/// As JSON: `{"files":[{"name":"packs/a.zip","size":1234,"sha256":"…"}]}`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Manifest {
    /// The files, sorted by name.
    pub files: Vec<Entry>,
}

/// One file of a [`Manifest`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    /// The file's name relative to the folder, its parts separated by `/`.
    pub name: String,
    /// Its length in bytes.
    pub size: u64,
    /// Its SHA-256, as 64 lower-case hexadecimal digits.
    pub sha256: String,
}

impl Manifest {
    /// The manifest of every regular file under `dir`, in sub-folders too.
    ///
    /// Symbolic links, names that are not UTF-8, names [`crate::is_valid_name`] refuses and a
    /// sync's temporary files are left out. A missing folder is an error, not an empty manifest:
    /// the caller decides what a folder that is not there means.
    pub fn of_dir(dir: &Path) -> io::Result<Self> {
        let mut files = Vec::new();
        walk(dir, "", &mut |name, path| {
            let (size, sha256) = hash_file(path)?;
            files.push(Entry { name, size, sha256 });
            Ok(())
        })?;
        files.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(Self { files })
    }

    /// The entry named `name`, if the manifest lists it.
    #[must_use]
    pub fn get(&self, name: &str) -> Option<&Entry> {
        self.files.iter().find(|entry| entry.name == name)
    }
}

/// Calls `found` with the relative name and the path of every regular file under `dir`.
pub(crate) fn walk(
    dir: &Path,
    prefix: &str,
    found: &mut dyn FnMut(String, &Path) -> io::Result<()>,
) -> io::Result<()> {
    let mut children = std::fs::read_dir(dir)?.collect::<io::Result<Vec<_>>>()?;
    children.sort_by_key(std::fs::DirEntry::file_name);
    for child in children {
        let Some(part) = child.file_name().to_str().map(str::to_owned) else {
            tracing::warn!("left a file whose name is not UTF-8 out of a manifest");
            continue;
        };
        let name = format!("{prefix}{part}");
        let kind = child.file_type()?;
        if kind.is_dir() {
            walk(&child.path(), &format!("{name}/"), found)?;
        } else if kind.is_file() {
            if part.starts_with(crate::TEMP_PREFIX) {
                continue;
            }
            if !is_valid_name(&name) {
                tracing::warn!("left {name:?} out of a manifest: the name cannot be mirrored");
                continue;
            }
            found(name, &child.path())?;
        }
    }
    Ok(())
}

/// The length and SHA-256 of the file at `path`.
pub(crate) fn hash_file(path: &Path) -> io::Result<(u64, String)> {
    let mut file = File::open(path)?;
    let mut digest = Sha256::new();
    let mut buf = vec![0; 64 * 1024];
    let mut size = 0;
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        digest.update(&buf[..n]);
        size += n as u64;
    }
    Ok((size, hex(&digest.finalize())))
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}
