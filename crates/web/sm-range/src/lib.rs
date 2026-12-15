//! Files served and read by HTTP byte range.
//!
//! - **The server half**, [`serve_file`], answers a request for one file on an axum server: `206`
//!   with `Content-Range` for a single range, `200` for the whole file, `416` for a range past the
//!   end. Every answer carries an `ETag`, and `If-Range` is honored.
//! - **The client half**, [`Client`] and [`RemoteFile`], reads such a file as a
//!   `Read + Seek + Send + Sync` source: it fetches blocks by range, reads ahead, and keeps them in
//!   a disk cache bounded in bytes, evicting the least recently used. Anything that reads a seekable
//!   source reads a remote file the same way, a package container included. Every request carries
//!   [`Options::headers`], so a server that wants a read token gets one.
//!
//! A server that does not answer is told apart from one that answers wrongly:
//! [`RangeError::is_unreachable`], and [`RangeError::find`] for an error that came out of `Read` or
//! `Seek`.
//!
//! The client is blocking and speaks plain HTTP. HTTPS works once the application has installed a
//! rustls crypto provider, as it must for any other `ureq` use in the family.
//!
//! KaraokeMachine's song library serves package files through this and its machines read them
//! through it; PianoMachine's library adopts it in the same plan.

mod cache;
mod client;
mod range;
mod serve;

pub use client::{Client, Options, RangeError, RemoteFile};
pub use range::{ContentRange, Requested, parse_content_range, parse_range};
pub use serve::{etag, serve_file};
