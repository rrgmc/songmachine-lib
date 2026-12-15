//! Binary package container, safe linked-file paths, and package file naming.
//!
//! Each application supplies its own [`Format`] (opening magic, closing magic, and whether
//! version-2 linked entries are enabled) and keeps its own manifest schema and song layout.
//!
//! A container reads from any `Read + Seek` source, not only a `File`, and a [`Window`] over one
//! stored entry reads through the same source.

pub mod container;
pub mod linked;
pub mod naming;
pub mod window;

pub use container::{
    CONTAINER_VERSION, CONTAINER_VERSION_LINKED, CappedRead, Container, ContainerError, Entry,
    FOOTER_LEN, Format, HEADER_LEN, MAX_DIRECTORY_BYTES, Method, Writer, read_capped,
};
pub use linked::{LinkedFile, LinkedPathError};
pub use naming::{MAX_STEM_CHARS, file_stem, is_safe_name, name_slug};
pub use window::Window;
