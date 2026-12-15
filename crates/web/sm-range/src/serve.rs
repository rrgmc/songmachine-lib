//! The server half: one file, answered by byte range.

use std::io::{Seek, SeekFrom};
use std::path::PathBuf;
use std::pin::Pin;
use std::task::{Context, Poll};
use std::time::UNIX_EPOCH;

use axum::body::{Body, Bytes};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use tokio::io::{AsyncRead, ReadBuf};

use crate::range::{Requested, parse_range};

/// Largest chunk the body is sent in.
const CHUNK: usize = 64 * 1024;

/// Answers a request for the file at `path`, honoring a single-range `Range` header.
///
/// - No `Range`, or one this server ignores: `200` with the whole file.
/// - One satisfiable range: `206` with `Content-Range: bytes start-end/len`.
/// - A range that starts past the end: `416` with `Content-Range: bytes */len`.
/// - An `If-Range` that does not match the file's current `ETag`: `200`, so a client reading a
///   file that changed under it gets the new file whole rather than a piece of it.
///
/// Every answer carries `Accept-Ranges: bytes` and a strong `ETag` made from the file's length and
/// modification time. The body is streamed from the disk in chunks, so a range of a large file is
/// never held in memory. A missing file or a folder is `404`; any other failure to open it is
/// `500`. `path` is opened as given: checking that it is one the caller means to serve is the
/// caller's job, done before calling this.
///
/// The content type is `application/octet-stream`; a caller that knows better replaces it on the
/// returned response.
pub async fn serve_file(path: impl Into<PathBuf>, headers: &HeaderMap) -> Response {
    let path = path.into();
    let opened = tokio::task::spawn_blocking(move || -> std::io::Result<_> {
        let file = std::fs::File::open(&path)?;
        let meta = file.metadata()?;
        if !meta.is_file() {
            return Err(std::io::ErrorKind::NotFound.into());
        }
        Ok((file, meta))
    })
    .await;
    let (file, meta) = match opened {
        Ok(Ok(opened)) => opened,
        Ok(Err(error)) if error.kind() == std::io::ErrorKind::NotFound => {
            return StatusCode::NOT_FOUND.into_response();
        }
        Ok(Err(error)) => {
            tracing::warn!("could not open a file to serve: {error}");
            return StatusCode::INTERNAL_SERVER_ERROR.into_response();
        }
        Err(_) => return StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    };

    let len = meta.len();
    let tag = etag(&meta);
    let requested = match headers.get(header::RANGE).and_then(|v| v.to_str().ok()) {
        Some(_) if if_range_differs(headers, &tag) => Requested::Whole,
        Some(value) => parse_range(value, len),
        None => Requested::Whole,
    };

    let mut response = match requested {
        Requested::Whole => body_response(file, 0, len, StatusCode::OK).await,
        Requested::Part { start, end } => {
            let mut response =
                body_response(file, start, end - start + 1, StatusCode::PARTIAL_CONTENT).await;
            if response.status() == StatusCode::PARTIAL_CONTENT {
                insert(
                    response.headers_mut(),
                    header::CONTENT_RANGE,
                    &format!("bytes {start}-{end}/{len}"),
                );
            }
            response
        }
        Requested::Unsatisfiable => {
            let mut response = StatusCode::RANGE_NOT_SATISFIABLE.into_response();
            insert(
                response.headers_mut(),
                header::CONTENT_RANGE,
                &format!("bytes */{len}"),
            );
            response
        }
    };
    let headers = response.headers_mut();
    insert(headers, header::ACCEPT_RANGES, "bytes");
    insert(headers, header::ETAG, &tag);
    response
}

/// The strong `ETag` [`serve_file`] sends for a file: its length and modification time, quoted.
#[must_use]
pub fn etag(meta: &std::fs::Metadata) -> String {
    let modified = meta
        .modified()
        .ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |since| since.as_nanos());
    format!("\"{:x}-{modified:x}\"", meta.len())
}

fn if_range_differs(headers: &HeaderMap, tag: &str) -> bool {
    headers
        .get(header::IF_RANGE)
        .is_some_and(|value| value.to_str().map_or(true, |value| value.trim() != tag))
}

fn insert(headers: &mut HeaderMap, name: header::HeaderName, value: &str) {
    if let Ok(value) = HeaderValue::from_str(value) {
        headers.insert(name, value);
    }
}

async fn body_response(
    mut file: std::fs::File,
    start: u64,
    len: u64,
    status: StatusCode,
) -> Response {
    if start > 0 {
        let seeked = tokio::task::spawn_blocking(move || {
            file.seek(SeekFrom::Start(start))?;
            Ok::<_, std::io::Error>(file)
        })
        .await;
        file = match seeked {
            Ok(Ok(file)) => file,
            _ => return StatusCode::INTERNAL_SERVER_ERROR.into_response(),
        };
    }
    let stream = FileStream {
        file: tokio::fs::File::from_std(file),
        left: len,
        buf: vec![0; CHUNK.min(usize::try_from(len).unwrap_or(CHUNK))],
    };
    let mut response = (status, Body::from_stream(stream)).into_response();
    insert(
        response.headers_mut(),
        header::CONTENT_TYPE,
        "application/octet-stream",
    );
    insert(
        response.headers_mut(),
        header::CONTENT_LENGTH,
        &len.to_string(),
    );
    response
}

/// `len` bytes of a file from where it is positioned, chunk by chunk.
struct FileStream {
    file: tokio::fs::File,
    left: u64,
    buf: Vec<u8>,
}

impl futures_core::Stream for FileStream {
    type Item = std::io::Result<Bytes>;

    fn poll_next(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        let this = self.get_mut();
        if this.left == 0 {
            return Poll::Ready(None);
        }
        let want = usize::try_from(this.left)
            .unwrap_or(usize::MAX)
            .min(this.buf.len());
        let mut read = ReadBuf::new(&mut this.buf[..want]);
        match Pin::new(&mut this.file).poll_read(cx, &mut read) {
            Poll::Pending => Poll::Pending,
            Poll::Ready(Err(error)) => {
                this.left = 0;
                Poll::Ready(Some(Err(error)))
            }
            Poll::Ready(Ok(())) if read.filled().is_empty() => {
                // The file is shorter than it was when it was opened.
                this.left = 0;
                Poll::Ready(Some(Err(std::io::ErrorKind::UnexpectedEof.into())))
            }
            Poll::Ready(Ok(())) => {
                let chunk = Bytes::copy_from_slice(read.filled());
                this.left -= chunk.len() as u64;
                Poll::Ready(Some(Ok(chunk)))
            }
        }
    }
}
