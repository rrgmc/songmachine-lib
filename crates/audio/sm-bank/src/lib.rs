//! Known General MIDI SoundFont catalog, digest verification, and verified download/install.
//!
//! The compiled catalog lives in [`catalog`] (parsed from `data/soundfont-banks.conf`), the
//! hashing and zip-extraction primitives live in [`digest`], and the HTTPS download and
//! marker-based installer live in [`fetch`].

pub mod catalog;
pub mod digest;
pub mod fetch;
mod tls;

pub use catalog::{CatalogBank, OFFERED, Status, TABLE, bank, catalog, colombo, fetchable};
pub use fetch::{
    ArchiveBank, BankError, COLOMBO_ARCHIVE, Progress, download_to_part, fetch_catalog_bank,
    http_agent, install, install_from_archive, installed,
};
