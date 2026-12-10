//! Binary package container, safe linked-file paths, and package file naming.
//!
//! Each application supplies its own [`Format`] (opening magic, closing magic, and whether
//! version-2 linked entries are enabled) and keeps its own manifest schema and song layout.

pub mod container;
pub mod linked;
pub mod naming;

pub use container::{
    CONTAINER_VERSION, CONTAINER_VERSION_LINKED, CappedRead, Container, ContainerError, Entry,
    FOOTER_LEN, Format, HEADER_LEN, MAX_DIRECTORY_BYTES, Method, Writer, read_capped,
};
pub use linked::{LinkedFile, LinkedPathError};
pub use naming::{MAX_STEM_CHARS, file_stem, is_safe_name, name_slug};
