//! Every other platform (iOS, Android): no file associations to register.

use super::*;
use anyhow::bail;

pub fn register(_program: &Program, _types: &[FileType], _exe: &Path) -> Result<()> {
    bail!("this platform has no file association to register")
}

pub fn unregister(_program: &Program, _types: &[FileType]) -> Result<()> {
    bail!("this platform has no file association to remove")
}
