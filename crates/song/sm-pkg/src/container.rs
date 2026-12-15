//! The binary package container: header, entries, directory, and footer.
//!
//! ```text
//! 0                header: opening magic (8), container version (2), flags (4), reserved (2)
//! 16               the entries, back to back (no per-entry header)
//!                  the directory: entry count (4), then one record per entry
//!                  footer: directory offset (8), directory length (8), closing magic (8)
//! ```
//!
//! Every offset and length is `u64` and every integer is little-endian.

use std::collections::BTreeMap;
use std::io::{Read, Seek, SeekFrom, Write};

use crc32fast::Hasher;
use flate2::Compression;
use flate2::write::{DeflateDecoder, DeflateEncoder};

use crate::linked;
use crate::window::Window;

/// Container version for packages that bundle their entries.
pub const CONTAINER_VERSION: u16 = 1;

/// Container version for packages that hold [`Method::Linked`] entries.
pub const CONTAINER_VERSION_LINKED: u16 = 2;

/// Header size in bytes: opening magic (8), version (2), flags (4), reserved (2).
pub const HEADER_LEN: u64 = 16;

/// Byte offset of the `u32` flags word in the header.
const FLAGS_AT: usize = 10;

/// Footer size in bytes: directory offset (8), directory length (8), closing magic (8).
pub const FOOTER_LEN: u64 = 24;

/// Maximum directory size this reader will allocate in memory (4 MiB).
pub const MAX_DIRECTORY_BYTES: u64 = 4 * 1024 * 1024;

/// Streaming copy buffer size (1 MiB).
const COPY_BUFFER: usize = 1 << 20;

/// Fixed deflate level so identical inputs produce byte-identical packages.
const DEFLATE_LEVEL: Compression = Compression::new(6);

/// Magic bytes and optional linked-entry flag for a package container format.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Format {
    /// First eight bytes of the file.
    pub magic: [u8; 8],
    /// Last eight bytes of the file, distinct from `magic`.
    pub footer_magic: [u8; 8],
    /// Bit in the header flags word indicating a version-2 linked container, or `None` if this
    /// format only allows version-1 bundled containers.
    pub linked_flag: Option<u32>,
}

/// How an entry's bytes are held.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Method {
    /// Written verbatim so the entry is a seekable byte range.
    Stored,
    /// Raw deflate compressed.
    Deflate,
    /// Stored externally; the entry name is a validated relative path below a configured root.
    Linked,
}

impl Method {
    const fn code(self) -> u8 {
        match self {
            Self::Stored => 0,
            Self::Deflate => 1,
            Self::Linked => 2,
        }
    }

    const fn from_code(code: u8) -> Option<Self> {
        match code {
            0 => Some(Self::Stored),
            1 => Some(Self::Deflate),
            2 => Some(Self::Linked),
            _ => None,
        }
    }
}

/// One entry recorded in the container directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// Entry name using forward slashes.
    pub name: String,
    /// Storage method.
    pub method: Method,
    /// Byte offset from the start of the container (0 for [`Method::Linked`]).
    pub offset: u64,
    /// Byte length stored inside the container (equals `real_len` for [`Method::Stored`], 0 for
    /// [`Method::Linked`]).
    pub stored_len: u64,
    /// Uncompressed byte length.
    pub real_len: u64,
    /// CRC-32 of the uncompressed bytes.
    pub crc: u32,
}

/// Why a container could not be read or written.
#[derive(Debug, thiserror::Error)]
pub enum ContainerError {
    /// Underlying I/O error.
    #[error("could not read or write the package: {0}")]
    Io(#[from] std::io::Error),
    /// The input does not begin with the expected package magic or is smaller than header + footer.
    #[error("not a package file")]
    NotAPackage,
    /// The container version is not supported by this format.
    #[error("package container version {0} is not supported")]
    UnsupportedContainer(u16),
    /// The container structure or checksum is invalid.
    #[error("malformed package: {0}")]
    Malformed(String),
    /// An entry exceeded the caller's size limit.
    #[error("package entry '{0}' exceeds the allowed size limit")]
    TooLarge(String),
}

/// Why a capped read stopped.
#[derive(Debug)]
pub enum CappedRead {
    /// The stream produced more bytes than the caller's limit.
    TooLarge,
    /// Underlying I/O error.
    Io(std::io::Error),
}

/// Reads at most `limit` bytes from `reader`, refusing more rather than allocating unboundedly.
///
/// `declared` is only an allocation hint, clamped to `limit`.
pub fn read_capped(
    reader: &mut impl Read,
    declared: u64,
    limit: u64,
) -> Result<Vec<u8>, CappedRead> {
    let hint = usize::try_from(declared.min(limit)).unwrap_or(usize::MAX);
    let mut bytes = Vec::with_capacity(hint);
    reader
        .take(limit.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(CappedRead::Io)?;
    if bytes.len() as u64 > limit {
        return Err(CappedRead::TooLarge);
    }
    Ok(bytes)
}

/// An open package container holding its reader and validated directory.
///
/// The reader is any `Read + Seek` source. A `File` is the common case; a source that fetches the
/// package by byte range over the network reads the same way, because the container only ever
/// seeks to the header, the footer, the directory and the entry it is asked for. An I/O error from
/// the source comes back unchanged in [`ContainerError::Io`] or [`CappedRead::Io`], so a caller can
/// still tell its own source's failures apart.
#[derive(Debug)]
pub struct Container<R> {
    reader: R,
    flags: u32,
    entries: BTreeMap<String, Entry>,
    order: Vec<String>,
}

impl<R: Read + Seek> Container<R> {
    /// Opens a container, validating its header, footer, and directory against `format`.
    pub fn open(mut reader: R, format: Format) -> Result<Self, ContainerError> {
        let total = reader.seek(SeekFrom::End(0))?;
        if total < HEADER_LEN + FOOTER_LEN {
            return Err(ContainerError::NotAPackage);
        }

        reader.rewind()?;
        let mut header = [0_u8; HEADER_LEN as usize];
        reader.read_exact(&mut header)?;
        if header[..8] != format.magic {
            return Err(ContainerError::NotAPackage);
        }
        let version = u16::from_le_bytes([header[8], header[9]]);
        let flags = u32::from_le_bytes(
            header[FLAGS_AT..FLAGS_AT + 4]
                .try_into()
                .expect("four bytes"),
        );

        let linked = match (version, format.linked_flag) {
            (CONTAINER_VERSION, None) => false,
            (CONTAINER_VERSION, Some(bit)) => {
                if flags & bit != 0 {
                    return Err(ContainerError::Malformed(
                        "header disagrees with itself about whether it is a linked package"
                            .to_owned(),
                    ));
                }
                false
            }
            (CONTAINER_VERSION_LINKED, Some(bit)) => {
                if flags & bit == 0 {
                    return Err(ContainerError::Malformed(
                        "header disagrees with itself about whether it is a linked package"
                            .to_owned(),
                    ));
                }
                true
            }
            (other, _) => return Err(ContainerError::UnsupportedContainer(other)),
        };

        reader.seek(SeekFrom::Start(total - FOOTER_LEN))?;
        let mut footer = [0_u8; FOOTER_LEN as usize];
        reader.read_exact(&mut footer)?;
        if footer[16..24] != format.footer_magic {
            return Err(ContainerError::Malformed(
                "closing magic missing; package is truncated".to_owned(),
            ));
        }
        let directory_at = u64::from_le_bytes(footer[0..8].try_into().expect("eight bytes"));
        let directory_len = u64::from_le_bytes(footer[8..16].try_into().expect("eight bytes"));

        if directory_len > MAX_DIRECTORY_BYTES {
            return Err(ContainerError::Malformed(format!(
                "directory claims {directory_len} bytes, past the {MAX_DIRECTORY_BYTES} limit"
            )));
        }
        let directory_end = directory_at
            .checked_add(directory_len)
            .ok_or_else(|| ContainerError::Malformed("directory overflows the file".to_owned()))?;
        if directory_at < HEADER_LEN || directory_end != total - FOOTER_LEN {
            return Err(ContainerError::Malformed(
                "directory is not where the footer says it is".to_owned(),
            ));
        }

        reader.seek(SeekFrom::Start(directory_at))?;
        let mut directory = vec![0_u8; directory_len as usize];
        reader.read_exact(&mut directory)?;

        let (entries, order) = parse_directory(&directory, directory_at, linked)?;
        Ok(Self {
            reader,
            flags,
            entries,
            order,
        })
    }

    /// Raw header flags word (unknown bits preserved).
    #[must_use]
    pub fn flags(&self) -> u32 {
        self.flags
    }

    /// Looks up one entry by name.
    #[must_use]
    pub fn entry(&self, name: &str) -> Option<&Entry> {
        self.entries.get(name)
    }

    /// Whether the container holds an entry with this name.
    #[must_use]
    pub fn contains(&self, name: &str) -> bool {
        self.entries.contains_key(name)
    }

    /// Iterates every entry in the order it was written.
    pub fn entries(&self) -> impl Iterator<Item = &Entry> {
        self.order.iter().map(|name| {
            self.entries
                .get(name)
                .expect("entry named by write order exists")
        })
    }

    /// Reads an entry from its start, refusing expansion past `limit` without verifying its CRC.
    pub fn read_entry(&mut self, entry: &Entry, limit: u64) -> Result<Vec<u8>, CappedRead> {
        self.reader
            .seek(SeekFrom::Start(entry.offset))
            .map_err(CappedRead::Io)?;
        let mut ranged = (&mut self.reader).take(entry.stored_len);
        match entry.method {
            Method::Linked => Err(CappedRead::Io(std::io::Error::new(
                std::io::ErrorKind::Unsupported,
                format!("{} is a linked file and is not in the package", entry.name),
            ))),
            Method::Stored => read_capped(&mut ranged, entry.real_len, limit),
            Method::Deflate => {
                let mut sink = CappedSink {
                    bytes: Vec::with_capacity(
                        usize::try_from(entry.real_len.min(limit)).unwrap_or(usize::MAX),
                    ),
                    limit,
                };
                let mut decoder = DeflateDecoder::new(&mut sink);
                match std::io::copy(&mut ranged, &mut decoder) {
                    Ok(_) => {}
                    Err(error) if error.kind() == std::io::ErrorKind::WriteZero => {
                        return Err(CappedRead::TooLarge);
                    }
                    Err(error) => return Err(CappedRead::Io(error)),
                }
                match decoder.finish() {
                    Ok(_) => {}
                    Err(error) if error.kind() == std::io::ErrorKind::WriteZero => {
                        return Err(CappedRead::TooLarge);
                    }
                    Err(error) => return Err(CappedRead::Io(error)),
                }
                Ok(sink.bytes)
            }
        }
    }

    /// Reads a named entry, enforcing `limit` and verifying both its uncompressed length and CRC-32.
    ///
    /// Returns `None` if no entry has that name.
    pub fn read_verified(
        &mut self,
        name: &str,
        limit: u64,
    ) -> Option<Result<Vec<u8>, ContainerError>> {
        let entry = self.entries.get(name)?.clone();
        if entry.real_len > limit {
            return Some(Err(ContainerError::TooLarge(entry.name)));
        }
        let bytes = match self.read_entry(&entry, limit) {
            Ok(bytes) => bytes,
            Err(CappedRead::TooLarge) => return Some(Err(ContainerError::TooLarge(entry.name))),
            Err(CappedRead::Io(error)) => return Some(Err(ContainerError::Io(error))),
        };
        if bytes.len() as u64 != entry.real_len {
            return Some(Err(ContainerError::Malformed(format!(
                "{} expanded to {} bytes instead of {}",
                entry.name,
                bytes.len(),
                entry.real_len
            ))));
        }
        if crc32fast::hash(&bytes) != entry.crc {
            return Some(Err(ContainerError::Malformed(format!(
                "{} failed its CRC-32 check",
                entry.name
            ))));
        }
        Some(Ok(bytes))
    }

    /// Streams an entry through CRC-32 without holding its bytes in memory.
    pub fn verify(&mut self, entry: &Entry) -> Result<bool, ContainerError> {
        self.reader.seek(SeekFrom::Start(entry.offset))?;
        let mut ranged = (&mut self.reader).take(entry.stored_len);
        let mut crc = Hasher::new();
        let mut sink = Hashing {
            crc: &mut crc,
            count: 0,
        };
        match entry.method {
            Method::Linked => {
                return Err(ContainerError::Malformed(format!(
                    "{} is a linked file and is not in the package",
                    entry.name
                )));
            }
            Method::Stored => {
                std::io::copy(&mut ranged, &mut sink)?;
            }
            Method::Deflate => {
                let mut decoder = DeflateDecoder::new(&mut sink);
                std::io::copy(&mut ranged, &mut decoder)?;
                decoder.finish()?;
            }
        }
        let counted = sink.count;
        Ok(crc.finalize() == entry.crc && counted == entry.real_len)
    }

    /// Borrows the underlying reader mutably.
    pub fn reader_mut(&mut self) -> &mut R {
        &mut self.reader
    }

    /// Consumes the container and returns the underlying reader.
    pub fn into_inner(self) -> R {
        self.reader
    }

    /// Consumes the container and returns a seekable window over one stored entry.
    ///
    /// The directory is dropped and the reader kept, so the window reads the entry through the
    /// same handle the directory was read through. Only a [`Method::Stored`] entry has a byte range
    /// to seek into: a deflated or linked entry is refused with an
    /// [`Unsupported`](std::io::ErrorKind::Unsupported) I/O error.
    pub fn into_window(self, entry: &Entry) -> Result<Window<R>, ContainerError> {
        if entry.method != Method::Stored {
            return Err(ContainerError::Io(std::io::Error::new(
                std::io::ErrorKind::Unsupported,
                format!(
                    "{} is not stored uncompressed in the package and has no byte range",
                    entry.name
                ),
            )));
        }
        Ok(Window::new(self.reader, entry.offset, entry.stored_len)?)
    }
}

struct CappedSink {
    bytes: Vec<u8>,
    limit: u64,
}

impl Write for CappedSink {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        if self.bytes.len() as u64 + buf.len() as u64 > self.limit {
            return Err(std::io::Error::from(std::io::ErrorKind::WriteZero));
        }
        self.bytes.extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn parse_directory(
    directory: &[u8],
    directory_at: u64,
    linked: bool,
) -> Result<(BTreeMap<String, Entry>, Vec<String>), ContainerError> {
    let malformed = |what: &str| ContainerError::Malformed(what.to_owned());

    if directory.len() < 4 {
        return Err(malformed("directory is too short to hold a count"));
    }
    let count = u32::from_le_bytes(directory[0..4].try_into().expect("four bytes"));
    let mut at = 4usize;

    let mut entries = BTreeMap::new();
    let mut order = Vec::with_capacity(count as usize);
    for _ in 0..count {
        let take = |at: usize, len: usize| -> Result<&[u8], ContainerError> {
            directory
                .get(at..at + len)
                .ok_or_else(|| malformed("directory record runs past the directory"))
        };

        let name_len = u16::from_le_bytes(take(at, 2)?.try_into().expect("two bytes")) as usize;
        at += 2;
        let name = std::str::from_utf8(take(at, name_len)?)
            .map_err(|_| malformed("directory record names an entry that is not UTF-8"))?
            .to_owned();
        at += name_len;

        let method = Method::from_code(take(at, 1)?[0]).ok_or_else(|| {
            ContainerError::Malformed(format!("{name} uses an unknown storage method"))
        })?;
        at += 1;
        let offset = u64::from_le_bytes(take(at, 8)?.try_into().expect("eight bytes"));
        at += 8;
        let stored_len = u64::from_le_bytes(take(at, 8)?.try_into().expect("eight bytes"));
        at += 8;
        let real_len = u64::from_le_bytes(take(at, 8)?.try_into().expect("eight bytes"));
        at += 8;
        let crc = u32::from_le_bytes(take(at, 4)?.try_into().expect("four bytes"));
        at += 4;

        if method == Method::Linked {
            if !linked {
                return Err(ContainerError::Malformed(format!(
                    "{name} is a linked file in a package that is not linked"
                )));
            }
            if offset != 0 || stored_len != 0 {
                return Err(ContainerError::Malformed(format!(
                    "{name} is a linked file and claims bytes inside the package"
                )));
            }
            linked::check(&name).map_err(|error| ContainerError::Malformed(error.to_string()))?;
        } else {
            let end = offset.checked_add(stored_len).ok_or_else(|| {
                ContainerError::Malformed(format!(
                    "{name} claims a length that overflows the package"
                ))
            })?;
            if offset < HEADER_LEN || end > directory_at {
                return Err(ContainerError::Malformed(format!(
                    "{name} ends at {end} and entries end at {directory_at}; package is truncated"
                )));
            }
        }
        if method == Method::Stored && stored_len != real_len {
            return Err(ContainerError::Malformed(format!(
                "{name} is stored and claims two different lengths"
            )));
        }

        if entries
            .insert(
                name.clone(),
                Entry {
                    name: name.clone(),
                    method,
                    offset,
                    stored_len,
                    real_len,
                    crc,
                },
            )
            .is_some()
        {
            return Err(ContainerError::Malformed(format!(
                "{name} is in the directory twice"
            )));
        }
        order.push(name);
    }
    if at != directory.len() {
        return Err(malformed("directory is longer than its records"));
    }
    Ok((entries, order))
}

/// Writes a container entry by entry in the order provided.
pub struct Writer<W: Write> {
    writer: W,
    format: Format,
    linked: bool,
    at: u64,
    entries: Vec<Entry>,
}

impl<W: Write> Writer<W> {
    /// Starts a container with `flags == 0`, writing its header.
    pub fn new(writer: W, format: Format) -> Result<Self, ContainerError> {
        Self::with_flags(writer, format, 0)
    }

    /// Starts a container with the given header flags, writing its header.
    pub fn with_flags(mut writer: W, format: Format, flags: u32) -> Result<Self, ContainerError> {
        let linked = format.linked_flag.is_some_and(|bit| flags & bit != 0);
        let version = if linked {
            CONTAINER_VERSION_LINKED
        } else {
            CONTAINER_VERSION
        };
        let mut header = [0_u8; HEADER_LEN as usize];
        header[..8].copy_from_slice(&format.magic);
        header[8..10].copy_from_slice(&version.to_le_bytes());
        header[FLAGS_AT..FLAGS_AT + 4].copy_from_slice(&flags.to_le_bytes());
        writer.write_all(&header)?;
        Ok(Self {
            writer,
            format,
            linked,
            at: HEADER_LEN,
            entries: Vec::new(),
        })
    }

    /// Writes one entry from bytes already in memory.
    pub fn write_entry(
        &mut self,
        name: &str,
        method: Method,
        bytes: &[u8],
    ) -> Result<(), ContainerError> {
        self.stream_entry(name, method, &mut &bytes[..])?;
        Ok(())
    }

    /// Streams one entry from `source`, returning the uncompressed byte count read.
    pub fn stream_entry(
        &mut self,
        name: &str,
        method: Method,
        source: &mut impl Read,
    ) -> Result<u64, ContainerError> {
        let offset = self.at;
        let mut crc = Hasher::new();
        let mut counted = Counted {
            inner: &mut self.writer,
            count: 0,
        };
        let real_len = match method {
            Method::Linked => {
                return Err(ContainerError::Malformed(format!(
                    "{name} is a linked file, and a linked file's bytes are not written"
                )));
            }
            Method::Stored => copy_hashing(source, &mut counted, &mut crc)?,
            Method::Deflate => {
                let mut encoder = DeflateEncoder::new(&mut counted, DEFLATE_LEVEL);
                let real = copy_hashing(source, &mut encoder, &mut crc)?;
                encoder.finish()?;
                real
            }
        };
        let stored_len = counted.count;
        self.at += stored_len;
        self.entries.push(Entry {
            name: name.to_owned(),
            method,
            offset,
            stored_len,
            real_len,
            crc: crc.finalize(),
        });
        Ok(real_len)
    }

    /// Records a [`Method::Linked`] entry by hashing `source` without writing its bytes.
    pub fn link_entry(
        &mut self,
        name: &str,
        source: &mut impl Read,
    ) -> Result<u64, ContainerError> {
        if !self.linked {
            return Err(ContainerError::Malformed(format!(
                "{name} cannot be linked in a non-linked package"
            )));
        }
        linked::check(name).map_err(|error| ContainerError::Malformed(error.to_string()))?;
        let mut crc = Hasher::new();
        let real_len = copy_hashing(source, &mut std::io::sink(), &mut crc)?;
        self.entries.push(Entry {
            name: name.to_owned(),
            method: Method::Linked,
            offset: 0,
            stored_len: 0,
            real_len,
            crc: crc.finalize(),
        });
        Ok(real_len)
    }

    /// Copies one entry verbatim from another container without decoding or re-encoding it.
    pub fn raw_copy(
        &mut self,
        name: &str,
        source: &mut (impl Read + Seek),
        entry: &Entry,
    ) -> Result<(), ContainerError> {
        if entry.method == Method::Linked {
            if !self.linked {
                return Err(ContainerError::Malformed(format!(
                    "{name} cannot be linked in a non-linked package"
                )));
            }
            self.entries.push(Entry {
                name: name.to_owned(),
                ..entry.clone()
            });
            return Ok(());
        }
        source.seek(SeekFrom::Start(entry.offset))?;
        let offset = self.at;
        let mut ranged = source.take(entry.stored_len);
        let copied = std::io::copy(&mut ranged, &mut self.writer)?;
        if copied != entry.stored_len {
            return Err(ContainerError::Malformed(format!(
                "{name} is {} bytes in the source package and {copied} were read",
                entry.stored_len
            )));
        }
        self.at += copied;
        self.entries.push(Entry {
            name: name.to_owned(),
            method: entry.method,
            offset,
            stored_len: entry.stored_len,
            real_len: entry.real_len,
            crc: entry.crc,
        });
        Ok(())
    }

    /// Writes the directory and footer and returns the underlying writer.
    pub fn finish(mut self) -> Result<W, ContainerError> {
        let directory_at = self.at;
        let mut directory = Vec::with_capacity(64 * self.entries.len() + 4);
        let count = u32::try_from(self.entries.len()).map_err(|_| {
            ContainerError::Malformed("too many entries for a package directory".to_owned())
        })?;
        directory.extend_from_slice(&count.to_le_bytes());
        for entry in &self.entries {
            let name_len = u16::try_from(entry.name.len()).map_err(|_| {
                ContainerError::Malformed(format!("{} is too long to name", entry.name))
            })?;
            directory.extend_from_slice(&name_len.to_le_bytes());
            directory.extend_from_slice(entry.name.as_bytes());
            directory.push(entry.method.code());
            directory.extend_from_slice(&entry.offset.to_le_bytes());
            directory.extend_from_slice(&entry.stored_len.to_le_bytes());
            directory.extend_from_slice(&entry.real_len.to_le_bytes());
            directory.extend_from_slice(&entry.crc.to_le_bytes());
        }
        self.writer.write_all(&directory)?;

        let mut footer = [0_u8; FOOTER_LEN as usize];
        footer[0..8].copy_from_slice(&directory_at.to_le_bytes());
        footer[8..16].copy_from_slice(&(directory.len() as u64).to_le_bytes());
        footer[16..24].copy_from_slice(&self.format.footer_magic);
        self.writer.write_all(&footer)?;
        self.writer.flush()?;
        Ok(self.writer)
    }
}

struct Hashing<'a> {
    crc: &'a mut Hasher,
    count: u64,
}

impl Write for Hashing<'_> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.crc.update(buf);
        self.count += buf.len() as u64;
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

struct Counted<'a, W: Write> {
    inner: &'a mut W,
    count: u64,
}

impl<W: Write> Write for Counted<'_, W> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let written = self.inner.write(buf)?;
        self.count += written as u64;
        Ok(written)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.inner.flush()
    }
}

fn copy_hashing(
    source: &mut impl Read,
    sink: &mut impl Write,
    crc: &mut Hasher,
) -> Result<u64, ContainerError> {
    let mut buffer = vec![0_u8; COPY_BUFFER];
    let mut total = 0_u64;
    loop {
        let read = match source.read(&mut buffer) {
            Ok(0) => break,
            Ok(read) => read,
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(ContainerError::Io(error)),
        };
        crc.update(&buffer[..read]);
        sink.write_all(&buffer[..read])?;
        total += read as u64;
    }
    Ok(total)
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::*;

    const FLAG_LINKED: u32 = 1 << 1;

    const BUNDLED_FORMAT: Format = Format {
        magic: [b'S', b'M', b'P', b'K', b'G', 0x1a, 0x00, 0x00],
        footer_magic: *b"SMPKGEND",
        linked_flag: None,
    };

    const LINKED_FORMAT: Format = Format {
        magic: [b'S', b'M', b'P', b'K', b'G', 0x1a, 0x00, 0x00],
        footer_magic: *b"SMPKGEND",
        linked_flag: Some(FLAG_LINKED),
    };

    fn write_entries(format: Format, entries: &[(&str, Method, &[u8])]) -> Vec<u8> {
        let mut writer = Writer::new(Cursor::new(Vec::new()), format).expect("header");
        for (name, method, bytes) in entries {
            writer.write_entry(name, *method, bytes).expect("entry");
        }
        writer.finish().expect("finish").into_inner()
    }

    #[test]
    fn round_trips_stored_and_deflated_entries() {
        let raw = write_entries(
            BUNDLED_FORMAT,
            &[
                ("songs/001.mid", Method::Stored, b"MThd\x00\x00\x00\x06"),
                ("manifest.json", Method::Deflate, b"{\"format\":1}"),
            ],
        );
        let mut container = Container::open(Cursor::new(raw), BUNDLED_FORMAT).expect("open");
        assert_eq!(container.flags(), 0);
        assert_eq!(
            container
                .entries()
                .map(|e| e.name.as_str())
                .collect::<Vec<_>>(),
            vec!["songs/001.mid", "manifest.json"]
        );

        let mid = container.entry("songs/001.mid").expect("mid").clone();
        assert_eq!(
            container.read_entry(&mid, 1024).expect("read"),
            b"MThd\x00\x00\x00\x06"
        );
        assert!(container.verify(&mid).expect("verify"));

        let manifest = container
            .read_verified("manifest.json", 1024)
            .expect("present")
            .expect("verified");
        assert_eq!(manifest, b"{\"format\":1}");
        assert!(container.read_verified("missing", 1024).is_none());
    }

    #[test]
    fn detects_crc_corruption_on_verified_read_and_verify() {
        let mut raw = write_entries(BUNDLED_FORMAT, &[("a.bin", Method::Stored, b"hello world")]);
        raw[HEADER_LEN as usize] ^= 0xff;
        let mut container = Container::open(Cursor::new(raw), BUNDLED_FORMAT).expect("open");
        let entry = container.entry("a.bin").expect("entry").clone();
        assert!(!container.verify(&entry).expect("verify"));
        assert!(matches!(
            container.read_verified("a.bin", 1024),
            Some(Err(ContainerError::Malformed(_)))
        ));
    }

    #[test]
    fn enforces_read_limits_for_stored_and_deflated() {
        let payload = vec![b'A'; 4096];
        let raw = write_entries(
            BUNDLED_FORMAT,
            &[
                ("stored.bin", Method::Stored, &payload),
                ("deflate.bin", Method::Deflate, &payload),
            ],
        );
        let mut container = Container::open(Cursor::new(raw), BUNDLED_FORMAT).expect("open");
        let stored = container.entry("stored.bin").expect("stored").clone();
        let deflate = container.entry("deflate.bin").expect("deflate").clone();

        assert!(matches!(
            container.read_entry(&stored, 100),
            Err(CappedRead::TooLarge)
        ));
        assert!(matches!(
            container.read_entry(&deflate, 100),
            Err(CappedRead::TooLarge)
        ));
        assert!(matches!(
            container.read_verified("deflate.bin", 100),
            Some(Err(ContainerError::TooLarge(_)))
        ));
    }

    #[test]
    fn linked_container_round_trips_and_is_rejected_by_bundled_format() {
        let mut writer =
            Writer::with_flags(Cursor::new(Vec::new()), LINKED_FORMAT, FLAG_LINKED).expect("open");
        let len = writer
            .link_entry("rock/song.mid", &mut &b"midi-bytes"[..])
            .expect("link");
        assert_eq!(len, 10);
        writer
            .write_entry("manifest.json", Method::Deflate, b"{}")
            .expect("manifest");
        let bytes = writer.finish().expect("finish").into_inner();

        assert!(matches!(
            Container::open(Cursor::new(&bytes), BUNDLED_FORMAT),
            Err(ContainerError::UnsupportedContainer(
                CONTAINER_VERSION_LINKED
            ))
        ));

        let container = Container::open(Cursor::new(&bytes), LINKED_FORMAT).expect("open linked");
        assert_eq!(container.flags(), FLAG_LINKED);
        let linked_entry = container.entry("rock/song.mid").expect("linked");
        assert_eq!(linked_entry.method, Method::Linked);
        assert_eq!(linked_entry.real_len, 10);
        assert_eq!(linked_entry.crc, crc32fast::hash(b"midi-bytes"));
    }

    /// A source that is not a `File` and counts the bytes read through it.
    struct Counting {
        inner: Cursor<Vec<u8>>,
        read: u64,
    }

    impl Read for Counting {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            let read = self.inner.read(buf)?;
            self.read += read as u64;
            Ok(read)
        }
    }

    impl Seek for Counting {
        fn seek(&mut self, pos: SeekFrom) -> std::io::Result<u64> {
            self.inner.seek(pos)
        }
    }

    #[test]
    fn opens_any_seekable_source_and_windows_a_stored_entry() {
        let video = vec![7_u8; 64 * 1024];
        let raw = write_entries(
            BUNDLED_FORMAT,
            &[
                ("media/0001.mp4", Method::Stored, &video),
                ("manifest.json", Method::Deflate, b"{}"),
            ],
        );
        let source = Counting {
            inner: Cursor::new(raw),
            read: 0,
        };
        let container = Container::open(source, BUNDLED_FORMAT).expect("open");
        // Opening reads the header, the footer and the directory, never an entry's bytes.
        assert!(container.reader.read < 256, "{}", container.reader.read);

        let entry = container.entry("media/0001.mp4").expect("entry").clone();
        let mut window = container.into_window(&entry).expect("window");
        assert_eq!(window.len(), video.len() as u64);
        window.seek(SeekFrom::End(-4)).expect("seek");
        let mut tail = Vec::new();
        window.read_to_end(&mut tail).expect("read");
        assert_eq!(tail, [7, 7, 7, 7]);
    }

    #[test]
    fn a_deflated_entry_has_no_window() {
        let raw = write_entries(BUNDLED_FORMAT, &[("a.json", Method::Deflate, b"{}")]);
        let container = Container::open(Cursor::new(raw), BUNDLED_FORMAT).expect("open");
        let entry = container.entry("a.json").expect("entry").clone();
        assert!(matches!(
            container.into_window(&entry),
            Err(ContainerError::Io(error)) if error.kind() == std::io::ErrorKind::Unsupported
        ));
    }

    #[test]
    fn raw_copy_preserves_entries_without_reencoding() {
        let src_bytes = write_entries(
            BUNDLED_FORMAT,
            &[("song.mid", Method::Deflate, b"repeated repeated repeated")],
        );
        let mut src = Container::open(Cursor::new(src_bytes), BUNDLED_FORMAT).expect("open src");
        let entry = src.entry("song.mid").expect("entry").clone();

        let mut dst = Writer::new(Cursor::new(Vec::new()), BUNDLED_FORMAT).expect("dst");
        dst.raw_copy("song.mid", src.reader_mut(), &entry)
            .expect("copy");
        let dst_bytes = dst.finish().expect("finish").into_inner();

        let mut reopened = Container::open(Cursor::new(dst_bytes), BUNDLED_FORMAT).expect("reopen");
        assert_eq!(
            reopened
                .read_verified("song.mid", 1024)
                .expect("present")
                .expect("ok"),
            b"repeated repeated repeated"
        );
    }
}
