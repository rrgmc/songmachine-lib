//! A folder of files kept in step with a server's list, by name and checksum.
//!
//! - **The list**, [`Manifest`]: every file under a folder, by its relative name (`/`-separated),
//!   its size and its SHA-256, as JSON. [`Manifest::of_dir`] builds one from a folder.
//! - **The server half**, [`serve_manifest`] and [`serve_entry`], or the two of them mounted by
//!   [`router`]: `GET …/manifest.json` answers the manifest of a folder, and `GET …/files/{name}`
//!   answers one of its files, by range, through `sm_range::serve_file`.
//! - **The client half**, [`Mirror::sync`] (or the free [`sync`]): fetch the manifest, download what
//!   is missing or whose checksum differs, delete what the server no longer lists, and say so in a
//!   [`Report`].
//!
//! **A sync changes the folder all at once or not at all.** Every download goes to a temporary file
//! inside the destination and is checked against the manifest's size and checksum before anything
//! is renamed or deleted. A server that cannot be reached, a manifest naming a path that leaves the
//! folder, or a download that does not match its checksum leaves the folder exactly as it was: no
//! file is replaced and none is removed. Absence of the server is never evidence that a file went
//! away.
//!
//! The file URLs follow from the manifest's: a manifest at `<base>/manifest.json` has its files at
//! `<base>/files/<name>`, which is what [`router`] serves wherever it is nested.
//!
//! The client is blocking and speaks plain HTTP. HTTPS works once the application has installed a
//! rustls crypto provider, as it must for any other `ureq` use in the family.
//!
//! KaraokeMachine copies its song library's wallpaper packs into each machine's own folder through
//! this; PianoMachine adopts it in the same library-server plan.

mod manifest;
mod name;
mod serve;
mod sync;

pub use manifest::{Entry, Manifest};
pub use name::is_valid_name;
pub use serve::{MANIFEST_PATH, router, serve_entry, serve_manifest};
pub use sync::{Error, Mirror, Options, Report, file_url, sync};

/// The prefix of the temporary files a sync writes into the destination while it downloads.
///
/// A name starting with it is never listed in a manifest, and one left behind by an interrupted
/// sync is removed by the next.
pub const TEMP_PREFIX: &str = ".sm-mirror-";
