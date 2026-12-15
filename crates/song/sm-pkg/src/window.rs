//! An owned, seekable window over one stored entry, read through whatever the container was
//! opened from.
//!
//! A [`Container`](crate::Container) reads any `Read + Seek` source: a `File` on the disk, a
//! `Cursor` in a test, or a source that fetches a package over the network by byte range. A
//! [`Window`] is what a decoder holds once the directory has been read: the same source, an offset
//! and a length, and nothing else. It is `Send` and `Sync` whenever the source is, so it can move to
//! a decoder thread.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};

/// An owned, seekable window over one byte range of a source.
///
/// Positions are measured from the window's own start. Seeking past the end is permitted, as a
/// `File` permits it, and the next read returns nothing; seeking before the start is an error.
/// Every offset is `u64`, so an entry far into a large package never passes through `usize`.
///
/// The type parameter defaults to [`File`], the common case, which costs nothing over holding the
/// file handle with an offset.
#[derive(Debug)]
pub struct Window<R = File> {
    reader: R,
    start: u64,
    len: u64,
    pos: u64,
}

impl<R: Read + Seek> Window<R> {
    /// A window over `len` bytes of `reader` starting at `start`, positioned at its first byte.
    pub fn new(mut reader: R, start: u64, len: u64) -> std::io::Result<Self> {
        reader.seek(SeekFrom::Start(start))?;
        Ok(Self {
            reader,
            start,
            len,
            pos: 0,
        })
    }

    fn seek_within(&mut self, pos: u64) -> std::io::Result<u64> {
        self.reader
            .seek(SeekFrom::Start(self.start.saturating_add(pos)))?;
        self.pos = pos;
        Ok(pos)
    }
}

impl<R> Window<R> {
    /// How many bytes the window holds.
    #[must_use]
    pub fn len(&self) -> u64 {
        self.len
    }

    /// Whether the window holds no bytes.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Absolute offset of the window's first byte within the source.
    #[must_use]
    pub fn start(&self) -> u64 {
        self.start
    }

    /// Consumes the window and returns the source, positioned wherever the window left it.
    pub fn into_inner(self) -> R {
        self.reader
    }
}

impl<R: Read> Read for Window<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let remaining = self.len.saturating_sub(self.pos);
        if remaining == 0 {
            return Ok(0);
        }
        // Narrow downwards: `remaining` may exceed `usize` on a 32-bit target and `buf.len()`
        // cannot, so the `min` happens before the conversion. Without the clamp a reader runs out
        // of its entry and into the next one.
        let want = usize::try_from(remaining)
            .unwrap_or(usize::MAX)
            .min(buf.len());
        let read = self.reader.read(&mut buf[..want])?;
        self.pos = self.pos.saturating_add(read as u64);
        Ok(read)
    }
}

impl<R: Read + Seek> Seek for Window<R> {
    fn seek(&mut self, from: SeekFrom) -> std::io::Result<u64> {
        let target = match from {
            SeekFrom::Start(pos) => return self.seek_within(pos),
            SeekFrom::End(offset) => i128::from(self.len) + i128::from(offset),
            SeekFrom::Current(offset) => i128::from(self.pos) + i128::from(offset),
        };
        let target = u64::try_from(target).map_err(|_| {
            std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "cannot seek before the start of a package entry",
            )
        })?;
        self.seek_within(target)
    }

    fn stream_position(&mut self) -> std::io::Result<u64> {
        Ok(self.pos)
    }
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::*;

    #[test]
    fn reads_only_its_own_range_and_seeks_from_its_own_start() {
        let mut window = Window::new(Cursor::new(b"0123456789".to_vec()), 3, 4).expect("window");
        let mut all = Vec::new();
        window.read_to_end(&mut all).expect("read");
        assert_eq!(all, b"3456");

        assert_eq!(window.seek(SeekFrom::End(-1)).expect("seek"), 3);
        let mut one = [0_u8; 8];
        assert_eq!(window.read(&mut one).expect("read"), 1);
        assert_eq!(one[0], b'6');

        assert_eq!(window.seek(SeekFrom::Start(20)).expect("past end"), 20);
        assert_eq!(window.read(&mut one).expect("read"), 0);
        assert!(window.seek(SeekFrom::Current(-21)).is_err());
    }

    #[test]
    fn a_file_window_can_move_to_another_thread() {
        fn assert_owned<T: Read + Seek + Send + Sync + 'static>() {}
        assert_owned::<Window>();
        assert_owned::<Window<Cursor<Vec<u8>>>>();
    }
}
