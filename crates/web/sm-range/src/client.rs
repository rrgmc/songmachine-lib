//! The client half: a remote file read by range, through a bounded disk cache.

use std::collections::VecDeque;
use std::io::{Read, Seek, SeekFrom};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use crate::cache::{self, Cache, Known};
use crate::range::{ContentRange, parse_content_range};

/// How a [`Client`] fetches.
#[derive(Debug, Clone)]
pub struct Options {
    /// Bytes in one block, the unit the cache keeps and evicts. Default 256 KiB.
    pub block_size: u64,
    /// Blocks fetched in one request when a read misses, the first being the one asked for.
    /// Reading on through the following blocks then costs no further request. Default 8.
    pub read_ahead: u32,
    /// How long to wait for a connection before calling the server unreachable. Default 3 s.
    pub connect_timeout: Duration,
    /// How long one request may take from start to the last byte. Default 30 s.
    pub timeout: Duration,
    /// Headers sent with every request, the first one that learns the file's length included: a
    /// read token for instance, `("Authorization", "Bearer …")`.
    pub headers: Vec<(String, String)>,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            block_size: 256 * 1024,
            read_ahead: 8,
            connect_timeout: Duration::from_secs(3),
            timeout: Duration::from_secs(30),
            headers: Vec::new(),
        }
    }
}

/// Why a remote file could not be opened or read.
///
/// A failure inside [`Read`] or [`Seek`] arrives as a [`std::io::Error`] carrying one of these;
/// [`RangeError::find`] gets it back, through any layer that keeps the I/O error intact.
#[derive(Debug, thiserror::Error)]
pub enum RangeError {
    /// No answer: the connection was refused, timed out, or dropped, or the name did not resolve.
    #[error("{url} is not reachable: {source}")]
    Unreachable {
        /// The URL asked for.
        url: String,
        /// What the transport reported.
        #[source]
        source: Box<dyn std::error::Error + Send + Sync>,
    },
    /// The server answered with a status this client cannot use, such as `404`.
    #[error("{url} answered {status}")]
    Status {
        /// The URL asked for.
        url: String,
        /// The HTTP status code.
        status: u16,
    },
    /// The server answered a range request with the whole file.
    #[error("{url} is not served by range")]
    NoRanges {
        /// The URL asked for.
        url: String,
    },
    /// The file on the server is not the one this reader opened.
    #[error("{url} changed on the server while it was being read")]
    Changed {
        /// The URL asked for.
        url: String,
    },
    /// The answer did not say what a range answer must, or the URL could not be used.
    #[error("{url} answered in a way that cannot be read: {message}")]
    Malformed {
        /// The URL asked for.
        url: String,
        /// What was wrong.
        message: String,
    },
    /// The cache folder could not be opened.
    #[error("the cache folder cannot be used: {0}")]
    Cache(#[source] std::io::Error),
}

impl RangeError {
    /// Whether the server did not answer at all, as against answering wrongly.
    #[must_use]
    pub fn is_unreachable(&self) -> bool {
        matches!(self, Self::Unreachable { .. })
    }

    /// The `RangeError` inside an I/O error that came out of a [`RemoteFile`]'s `Read` or `Seek`.
    #[must_use]
    pub fn find(error: &std::io::Error) -> Option<&Self> {
        error.get_ref()?.downcast_ref::<Self>()
    }

    fn malformed(url: &str, message: impl Into<String>) -> Self {
        Self::Malformed {
            url: url.to_owned(),
            message: message.into(),
        }
    }

    fn transport(url: &str, error: ureq::Error) -> Self {
        match error {
            ureq::Error::Io(_)
            | ureq::Error::Timeout(_)
            | ureq::Error::HostNotFound
            | ureq::Error::ConnectionFailed
            | ureq::Error::Tls(_) => Self::Unreachable {
                url: url.to_owned(),
                source: Box::new(error),
            },
            other => Self::malformed(url, other.to_string()),
        }
    }
}

impl From<RangeError> for std::io::Error {
    fn from(error: RangeError) -> Self {
        let kind = match &error {
            RangeError::Unreachable { .. } => std::io::ErrorKind::NotConnected,
            RangeError::Status { status: 404, .. } => std::io::ErrorKind::NotFound,
            RangeError::Cache(source) => source.kind(),
            _ => std::io::ErrorKind::InvalidData,
        };
        Self::new(kind, error)
    }
}

/// Opens remote files and shares one disk cache and one connection pool between them.
///
/// Cloning is cheap and shares both. One `Client` per cache folder: two in one folder at once, in
/// one process or two, would each count the other's blocks wrongly.
#[derive(Debug, Clone)]
pub struct Client {
    shared: Arc<Shared>,
}

#[derive(Debug)]
struct Shared {
    agent: ureq::Agent,
    cache: Mutex<Cache>,
    options: Options,
}

impl Client {
    /// A client keeping at most `limit` bytes of blocks in `dir`, with default [`Options`].
    pub fn new(dir: impl Into<PathBuf>, limit: u64) -> Result<Self, RangeError> {
        Self::with_options(dir, limit, Options::default())
    }

    /// A client keeping at most `limit` bytes of blocks in `dir`.
    ///
    /// The folder is created if it is not there; blocks an earlier run left in it are kept, and
    /// evicted first if they are now over `limit`.
    pub fn with_options(
        dir: impl Into<PathBuf>,
        limit: u64,
        mut options: Options,
    ) -> Result<Self, RangeError> {
        options.block_size = options.block_size.max(1);
        options.read_ahead = options.read_ahead.max(1);
        let cache = Cache::open(dir.into(), limit).map_err(RangeError::Cache)?;
        let agent = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .timeout_connect(Some(options.connect_timeout))
            .timeout_global(Some(options.timeout))
            .build()
            .new_agent();
        Ok(Self {
            shared: Arc::new(Shared {
                agent,
                cache: Mutex::new(cache),
                options,
            }),
        })
    }

    /// Bytes of blocks the cache holds now.
    #[must_use]
    pub fn cached_bytes(&self) -> u64 {
        self.cache().total()
    }

    /// Opens the file at `url`, learning its length and `ETag` from the server.
    ///
    /// When the server does not answer and this cache has seen `url` before, the file opens from
    /// what was learned then: blocks already in the cache read, and any other read fails with
    /// [`RangeError::Unreachable`]. [`RemoteFile::is_cached`] says beforehand which it will be.
    /// When it has not, the error is [`RangeError::Unreachable`].
    pub fn open(&self, url: &str) -> Result<RemoteFile, RangeError> {
        let options = &self.shared.options;
        let first = options
            .block_size
            .saturating_mul(u64::from(options.read_ahead));
        let mut response = match self
            .get(url)
            .header("Range", format!("bytes=0-{}", first - 1))
            .call()
        {
            Ok(response) => response,
            Err(error) => {
                let error = RangeError::transport(url, error);
                if error.is_unreachable()
                    && let Some(known) = self.cache().known(url)
                {
                    return Ok(self.remote(url, known));
                }
                return Err(error);
            }
        };
        let etag = header(&response, "etag").map(str::to_owned);
        let content_range = header(&response, "content-range").and_then(parse_content_range);
        let (known, part) = match (response.status().as_u16(), content_range) {
            (206, Some(ContentRange::Part { start: 0, end, len })) => {
                (Known { len, etag }, Some(end + 1))
            }
            (416, Some(ContentRange::Unsatisfied { len: 0 })) => (Known { len: 0, etag }, None),
            (206 | 416, _) => {
                return Err(RangeError::malformed(url, "no usable Content-Range"));
            }
            (200, _) => {
                return Err(RangeError::NoRanges {
                    url: url.to_owned(),
                });
            }
            (status, _) => {
                return Err(RangeError::Status {
                    url: url.to_owned(),
                    status,
                });
            }
        };

        {
            let mut cache = self.cache();
            if let Some(before) = cache.known(url)
                && before != known
            {
                // A new version: the old one's blocks will never be asked for again.
                cache.forget(&cache::key(url, &before, options.block_size));
            }
            cache.remember(url, &known);
        }
        let mut file = self.remote(url, known);
        if let Some(count) = part {
            let bytes = read_body(url, &mut response, count)?;
            file.keep(0, &bytes);
        }
        Ok(file)
    }

    /// A GET for `url` carrying [`Options::headers`].
    fn get(&self, url: &str) -> ureq::RequestBuilder<ureq::typestate::WithoutBody> {
        let mut request = self.shared.agent.get(url);
        for (name, value) in &self.shared.options.headers {
            request = request.header(name, value);
        }
        request
    }

    fn remote(&self, url: &str, known: Known) -> RemoteFile {
        RemoteFile {
            client: self.clone(),
            url: url.to_owned(),
            key: cache::key(url, &known, self.shared.options.block_size),
            known,
            pos: 0,
            recent: VecDeque::new(),
        }
    }

    fn cache(&self) -> MutexGuard<'_, Cache> {
        self.shared
            .cache
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }
}

/// A file on an HTTP server, read by range: `Read + Seek + Send + Sync`.
///
/// A read that misses fetches [`Options::read_ahead`] blocks in one request, stopping early at a
/// block the cache already holds. The blocks of the last fetch are also held in memory, so reading
/// on works even with a cache too small to keep them. Every request after the first carries
/// `If-Range` with the `ETag` the file was opened with, so a file replaced on the server fails with
/// [`RangeError::Changed`] rather than mixing two versions.
#[derive(Debug)]
pub struct RemoteFile {
    client: Client,
    url: String,
    key: String,
    known: Known,
    pos: u64,
    recent: VecDeque<(u64, Arc<[u8]>)>,
}

impl RemoteFile {
    /// The file's length in bytes.
    #[must_use]
    pub fn len(&self) -> u64 {
        self.known.len
    }

    /// Whether the file is empty.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.known.len == 0
    }

    /// The URL it was opened from.
    #[must_use]
    pub fn url(&self) -> &str {
        &self.url
    }

    /// Whether every byte of `offset..offset + len` (clamped to the file) can be read without the
    /// server.
    #[must_use]
    pub fn is_cached(&self, offset: u64, len: u64) -> bool {
        let Some((first, last)) = self.blocks_of(offset, len) else {
            return true;
        };
        let cache = self.client.cache();
        (first..=last)
            .all(|index| self.in_memory(index).is_some() || cache.contains(&self.key, index))
    }

    /// Fetches into the cache whatever of `offset..offset + len` (clamped to the file) it does
    /// not hold yet.
    ///
    /// A range larger than the cache's limit is fetched, but only its last blocks stay.
    pub fn prefetch(&mut self, offset: u64, len: u64) -> Result<(), RangeError> {
        let Some((first, last)) = self.blocks_of(offset, len) else {
            return Ok(());
        };
        let mut index = first;
        while index <= last {
            if self.client.cache().contains(&self.key, index) {
                index += 1;
                continue;
            }
            index += self.fetch(index)?;
        }
        Ok(())
    }

    fn blocks_of(&self, offset: u64, len: u64) -> Option<(u64, u64)> {
        let end = offset.saturating_add(len).min(self.known.len);
        if offset >= end {
            return None;
        }
        let size = self.block_size();
        Some((offset / size, (end - 1) / size))
    }

    fn block_size(&self) -> u64 {
        self.client.shared.options.block_size
    }

    fn block_count(&self) -> u64 {
        self.known.len.div_ceil(self.block_size())
    }

    fn block_len(&self, index: u64) -> u64 {
        let start = index * self.block_size();
        self.block_size().min(self.known.len - start)
    }

    fn in_memory(&self, index: u64) -> Option<Arc<[u8]>> {
        self.recent
            .iter()
            .find(|(held, _)| *held == index)
            .map(|(_, bytes)| Arc::clone(bytes))
    }

    fn block(&mut self, index: u64) -> Result<Arc<[u8]>, RangeError> {
        if let Some(bytes) = self.in_memory(index) {
            return Ok(bytes);
        }
        let size = self.block_len(index);
        let cached = self.client.cache().get(&self.key, index, size);
        if let Some(bytes) = cached {
            let bytes: Arc<[u8]> = bytes.into();
            self.hold(index, Arc::clone(&bytes));
            return Ok(bytes);
        }
        self.fetch(index)?;
        self.in_memory(index)
            .ok_or_else(|| RangeError::malformed(&self.url, "a fetched block went missing"))
    }

    /// Fetches blocks from `first`, up to the read-ahead and stopping at one already cached.
    /// Returns how many it fetched.
    fn fetch(&mut self, first: u64) -> Result<u64, RangeError> {
        let options = &self.client.shared.options;
        let mut count = 1;
        {
            let cache = self.client.cache();
            while count < u64::from(options.read_ahead)
                && first + count < self.block_count()
                && !cache.contains(&self.key, first + count)
            {
                count += 1;
            }
        }
        let start = first * self.block_size();
        let end = ((first + count) * self.block_size()).min(self.known.len) - 1;

        let mut request = self
            .client
            .get(&self.url)
            .header("Range", format!("bytes={start}-{end}"));
        if let Some(tag) = &self.known.etag {
            request = request.header("If-Range", tag);
        }
        let mut response = request
            .call()
            .map_err(|error| RangeError::transport(&self.url, error))?;
        let changed = || RangeError::Changed {
            url: self.url.clone(),
        };
        match response.status().as_u16() {
            206 => {}
            200 if self.known.etag.is_some() => return Err(changed()),
            200 => {
                return Err(RangeError::NoRanges {
                    url: self.url.clone(),
                });
            }
            status => {
                return Err(RangeError::Status {
                    url: self.url.clone(),
                    status,
                });
            }
        }
        if header(&response, "etag") != self.known.etag.as_deref() {
            return Err(changed());
        }
        match header(&response, "content-range").and_then(parse_content_range) {
            Some(ContentRange::Part {
                start: got_start,
                end: got_end,
                len,
            }) if got_start == start && got_end == end && len == self.known.len => {}
            Some(ContentRange::Part { len, .. }) if len != self.known.len => return Err(changed()),
            _ => {
                return Err(RangeError::malformed(
                    &self.url,
                    "Content-Range is not the range asked for",
                ));
            }
        }
        let bytes = read_body(&self.url, &mut response, end - start + 1)?;
        self.keep(first, &bytes);
        Ok(count)
    }

    /// Splits fetched bytes starting at block `first` into blocks, keeping each in the cache and
    /// in memory.
    fn keep(&mut self, first: u64, bytes: &[u8]) {
        let size = usize::try_from(self.block_size()).unwrap_or(usize::MAX);
        let mut cache = self.client.cache();
        let mut held = Vec::new();
        for (offset, chunk) in bytes.chunks(size).enumerate() {
            let index = first + offset as u64;
            cache.put(&self.key, index, chunk);
            held.push((index, Arc::<[u8]>::from(chunk)));
        }
        drop(cache);
        for (index, chunk) in held {
            self.hold(index, chunk);
        }
    }

    fn hold(&mut self, index: u64, bytes: Arc<[u8]>) {
        self.recent.retain(|(held, _)| *held != index);
        self.recent.push_back((index, bytes));
        while self.recent.len() > self.client.shared.options.read_ahead as usize {
            self.recent.pop_front();
        }
    }
}

impl Read for RemoteFile {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if buf.is_empty() || self.pos >= self.known.len {
            return Ok(0);
        }
        let index = self.pos / self.block_size();
        let block = self.block(index)?;
        let within = usize::try_from(self.pos - index * self.block_size())
            .map_err(|_| std::io::Error::from(std::io::ErrorKind::InvalidInput))?;
        let count = (block.len() - within).min(buf.len());
        buf[..count].copy_from_slice(&block[within..within + count]);
        self.pos += count as u64;
        Ok(count)
    }
}

impl Seek for RemoteFile {
    fn seek(&mut self, from: SeekFrom) -> std::io::Result<u64> {
        let target = match from {
            SeekFrom::Start(pos) => i128::from(pos),
            SeekFrom::End(offset) => i128::from(self.known.len) + i128::from(offset),
            SeekFrom::Current(offset) => i128::from(self.pos) + i128::from(offset),
        };
        self.pos = u64::try_from(target).map_err(|_| {
            std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "cannot seek before the start of a remote file",
            )
        })?;
        Ok(self.pos)
    }

    fn stream_position(&mut self) -> std::io::Result<u64> {
        Ok(self.pos)
    }
}

fn header<'a>(response: &'a ureq::http::Response<ureq::Body>, name: &str) -> Option<&'a str> {
    response.headers().get(name)?.to_str().ok()
}

fn read_body(
    url: &str,
    response: &mut ureq::http::Response<ureq::Body>,
    count: u64,
) -> Result<Vec<u8>, RangeError> {
    let mut bytes = Vec::with_capacity(usize::try_from(count).unwrap_or(0));
    response
        .body_mut()
        .with_config()
        .limit(count)
        .reader()
        .read_to_end(&mut bytes)
        .map_err(|error| RangeError::Unreachable {
            url: url.to_owned(),
            source: Box::new(error),
        })?;
    if bytes.len() as u64 != count {
        return Err(RangeError::Unreachable {
            url: url.to_owned(),
            source: format!("{} of {count} bytes arrived", bytes.len()).into(),
        });
    }
    Ok(bytes)
}
