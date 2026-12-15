//! The server and the client against each other, on loopback only.

use std::io::{Cursor, Read, Seek, SeekFrom};
use std::net::Ipv4Addr;
use std::path::{Path, PathBuf};

use axum::Router;
use axum::extract;
use axum::http::{HeaderMap, StatusCode};
use axum::response::IntoResponse;
use axum::routing::get;
use sm_range::{Client, Options, RangeError, serve_file};

/// An axum server on its own runtime, serving one folder on `127.0.0.1` and a random port.
struct Server {
    runtime: Option<tokio::runtime::Runtime>,
    base: String,
}

impl Server {
    fn start(dir: &Path) -> Self {
        Self::start_guarded(dir, None)
    }

    /// As [`Server::start`], answering `401` to any request without `Authorization: <token>`
    /// when a token is given.
    fn start_guarded(dir: &Path, token: Option<&'static str>) -> Self {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .expect("runtime");
        let listener = runtime
            .block_on(tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)))
            .expect("bind loopback");
        let addr = listener.local_addr().expect("address");
        assert!(addr.ip().is_loopback());
        let dir = dir.to_path_buf();
        let app = Router::new().route(
            "/files/{name}",
            get(
                move |extract::Path(name): extract::Path<String>, headers: HeaderMap| {
                    let path = dir.join(name);
                    async move {
                        let given = headers.get("authorization").and_then(|v| v.to_str().ok());
                        if token.is_some() && given != token {
                            return StatusCode::UNAUTHORIZED.into_response();
                        }
                        serve_file(path, &headers).await
                    }
                },
            ),
        );
        runtime.spawn(async move { axum::serve(listener, app).await });
        Self {
            runtime: Some(runtime),
            base: format!("http://{addr}/files"),
        }
    }

    fn url(&self, name: &str) -> String {
        format!("{}/{name}", self.base)
    }

    /// Stops answering: the listener and every connection close.
    fn stop(&mut self) {
        if let Some(runtime) = self.runtime.take() {
            runtime.shutdown_background();
        }
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop();
    }
}

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("sm-range-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("served")).expect("scratch");
    dir
}

/// Bytes that differ at every offset a block boundary could fall on.
fn pattern(len: usize) -> Vec<u8> {
    let mut state = 0x1234_5678_u32;
    (0..len)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            state.to_le_bytes()[0]
        })
        .collect()
}

fn small_blocks() -> Options {
    Options {
        block_size: 4096,
        read_ahead: 4,
        ..Options::default()
    }
}

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .http_status_as_error(false)
        .build()
        .new_agent()
}

fn header(response: &ureq::http::Response<ureq::Body>, name: &str) -> Option<String> {
    Some(response.headers().get(name)?.to_str().ok()?.to_owned())
}

#[test]
fn the_server_answers_206_200_and_416() {
    let dir = scratch("server");
    let bytes = pattern(1000);
    std::fs::write(dir.join("served/f.bin"), &bytes).expect("write");
    let server = Server::start(&dir.join("served"));
    let agent = agent();
    let url = server.url("f.bin");

    let mut whole = agent.get(&url).call().expect("whole");
    assert_eq!(whole.status(), 200);
    assert_eq!(header(&whole, "accept-ranges").as_deref(), Some("bytes"));
    let tag = header(&whole, "etag").expect("etag");
    assert_eq!(whole.body_mut().read_to_vec().expect("body"), bytes);

    let mut part = agent
        .get(&url)
        .header("Range", "bytes=10-19")
        .call()
        .expect("part");
    assert_eq!(part.status(), 206);
    assert_eq!(
        header(&part, "content-range").as_deref(),
        Some("bytes 10-19/1000")
    );
    assert_eq!(part.body_mut().read_to_vec().expect("body"), &bytes[10..20]);

    let mut suffix = agent
        .get(&url)
        .header("Range", "bytes=-5")
        .header("If-Range", &tag)
        .call()
        .expect("suffix");
    assert_eq!(suffix.status(), 206);
    assert_eq!(
        suffix.body_mut().read_to_vec().expect("body"),
        &bytes[995..]
    );

    let past = agent
        .get(&url)
        .header("Range", "bytes=1000-")
        .call()
        .expect("past");
    assert_eq!(past.status(), 416);
    assert_eq!(
        header(&past, "content-range").as_deref(),
        Some("bytes */1000")
    );

    let stale = agent
        .get(&url)
        .header("Range", "bytes=0-9")
        .header("If-Range", "\"another\"")
        .call()
        .expect("stale");
    assert_eq!(
        stale.status(),
        200,
        "an If-Range that does not match gets the whole file"
    );

    let missing = agent
        .get(server.url("nothing.bin"))
        .call()
        .expect("missing");
    assert_eq!(missing.status(), 404);

    drop(server);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn the_client_reads_what_the_server_holds_within_its_cache_limit() {
    let dir = scratch("client");
    let bytes = pattern(256 * 1024 + 123);
    std::fs::write(dir.join("served/f.bin"), &bytes).expect("write");
    let server = Server::start(&dir.join("served"));
    let limit = 64 * 1024;
    let client = Client::with_options(dir.join("cache"), limit, small_blocks()).expect("client");

    let mut file = client.open(&server.url("f.bin")).expect("open");
    assert_eq!(file.len(), bytes.len() as u64);
    let mut all = Vec::new();
    file.read_to_end(&mut all).expect("read");
    assert_eq!(all, bytes);
    assert!(client.cached_bytes() <= limit, "{}", client.cached_bytes());

    for offset in [0_u64, 4095, 4096, 100_000, 200_001, bytes.len() as u64 - 7] {
        file.seek(SeekFrom::Start(offset)).expect("seek");
        let mut some = vec![0; 9000];
        let read = file.read(&mut some).expect("read");
        assert!(read > 0);
        let at = offset as usize;
        assert_eq!(&some[..read], &bytes[at..at + read], "at {offset}");
    }
    assert_eq!(
        file.seek(SeekFrom::End(10)).expect("past end"),
        bytes.len() as u64 + 10
    );
    assert_eq!(file.read(&mut [0; 8]).expect("read"), 0);
    assert!(client.cached_bytes() <= limit);

    let empty_path = dir.join("served/empty.bin");
    std::fs::write(&empty_path, b"").expect("write");
    let mut empty = client.open(&server.url("empty.bin")).expect("open empty");
    assert!(empty.is_empty());
    assert_eq!(empty.read(&mut [0; 8]).expect("read"), 0);

    assert!(matches!(
        client.open(&server.url("nothing.bin")),
        Err(RangeError::Status { status: 404, .. })
    ));

    drop(server);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_cached_file_reads_with_the_server_gone_and_the_rest_is_unreachable() {
    let dir = scratch("offline");
    let bytes = pattern(100 * 1024);
    std::fs::write(dir.join("served/f.bin"), &bytes).expect("write");
    let mut server = Server::start(&dir.join("served"));
    let url = server.url("f.bin");
    {
        let client =
            Client::with_options(dir.join("cache"), 1 << 20, small_blocks()).expect("client");
        let mut file = client.open(&url).expect("open");
        file.prefetch(0, 40_000).expect("prefetch");
        assert!(file.is_cached(0, 40_000));
        assert!(!file.is_cached(0, 50_000));
    }
    server.stop();

    // A new client on the same folder, as after a restart.
    let client = Client::with_options(dir.join("cache"), 1 << 20, small_blocks()).expect("client");
    let mut file = client
        .open(&url)
        .expect("opens from what the cache learned");
    assert_eq!(file.len(), bytes.len() as u64);
    assert!(file.is_cached(0, 40_000));
    let mut start = vec![0; 40_000];
    file.read_exact(&mut start).expect("cached read");
    assert_eq!(start, &bytes[..40_000]);

    file.seek(SeekFrom::Start(90_000)).expect("seek");
    let error = file
        .read(&mut [0; 16])
        .expect_err("not cached and no server");
    assert!(
        RangeError::find(&error).is_some_and(RangeError::is_unreachable),
        "{error}"
    );

    let never = client
        .open(&format!("{url}.other"))
        .expect_err("never seen");
    assert!(never.is_unreachable(), "{never}");

    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_server_that_wants_a_token_answers_401_without_it_and_206_with_it() {
    const TOKEN: &str = "Bearer read-token";
    let dir = scratch("token");
    // Longer than the first request's read-ahead, so later fetches must carry the token too.
    let bytes = pattern(40 * 1024 + 5);
    std::fs::write(dir.join("served/f.bin"), &bytes).expect("write");
    let server = Server::start_guarded(&dir.join("served"), Some(TOKEN));
    let url = server.url("f.bin");

    let without =
        Client::with_options(dir.join("cache-without"), 1 << 20, small_blocks()).expect("client");
    assert!(matches!(
        without.open(&url),
        Err(RangeError::Status { status: 401, .. })
    ));

    let options = Options {
        headers: vec![("Authorization".to_owned(), TOKEN.to_owned())],
        ..small_blocks()
    };
    let with = Client::with_options(dir.join("cache-with"), 1 << 20, options).expect("client");
    let mut file = with.open(&url).expect("open with the token");
    let mut all = Vec::new();
    file.read_to_end(&mut all).expect("read with the token");
    assert_eq!(all, bytes);

    drop(server);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_port_nobody_listens_on_is_unreachable() {
    let dir = scratch("dead");
    let port = {
        let listener = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).expect("bind");
        listener.local_addr().expect("address").port()
    };
    let client = Client::with_options(dir.join("cache"), 0, small_blocks()).expect("client");
    let error = client
        .open(&format!("http://127.0.0.1:{port}/files/f.bin"))
        .expect_err("nobody there");
    assert!(error.is_unreachable(), "{error}");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_file_replaced_on_the_server_is_refused_rather_than_mixed() {
    let dir = scratch("changed");
    std::fs::write(dir.join("served/f.bin"), pattern(64 * 1024)).expect("write");
    let server = Server::start(&dir.join("served"));
    let client = Client::with_options(dir.join("cache"), 1 << 20, small_blocks()).expect("client");
    let mut file = client.open(&server.url("f.bin")).expect("open");

    std::fs::write(dir.join("served/f.bin"), pattern(70 * 1024)).expect("replace");
    file.seek(SeekFrom::Start(60_000)).expect("seek");
    let error = file.read(&mut [0; 16]).expect_err("changed");
    assert!(
        matches!(RangeError::find(&error), Some(RangeError::Changed { .. })),
        "{error}"
    );

    let reopened = client.open(&server.url("f.bin")).expect("reopen");
    assert_eq!(reopened.len(), 70 * 1024);

    drop(server);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_package_opens_over_the_network_as_it_does_from_a_file() {
    const FORMAT: sm_pkg::Format = sm_pkg::Format {
        magic: [b'S', b'M', b'T', b'S', b'T', 0x1a, 0x00, 0x00],
        footer_magic: *b"SMTSTEND",
        linked_flag: None,
    };
    let dir = scratch("package");
    let video = pattern(300 * 1024);
    let mut writer = sm_pkg::Writer::new(Cursor::new(Vec::new()), FORMAT).expect("writer");
    writer
        .write_entry("media/0001.mp4", sm_pkg::Method::Stored, &video)
        .expect("video");
    writer
        .write_entry("manifest.json", sm_pkg::Method::Deflate, b"{\"songs\":[]}")
        .expect("manifest");
    let package = writer.finish().expect("finish").into_inner();
    std::fs::write(dir.join("served/p.pkg"), &package).expect("write");

    let mut server = Server::start(&dir.join("served"));
    let client = Client::with_options(dir.join("cache"), 1 << 20, small_blocks()).expect("client");
    let remote = client.open(&server.url("p.pkg")).expect("open");
    let mut container = sm_pkg::Container::open(remote, FORMAT).expect("container");
    let manifest = container
        .read_verified("manifest.json", 1024)
        .expect("present")
        .expect("verified");
    assert_eq!(manifest, b"{\"songs\":[]}");

    let entry = container.entry("media/0001.mp4").expect("entry").clone();
    let mut window = container.into_window(&entry).expect("window");
    let mut opening = vec![0; 20_000];
    window.read_exact(&mut opening).expect("opening");
    assert_eq!(opening, &video[..20_000]);

    server.stop();
    window.seek(SeekFrom::Start(250_000)).expect("seek");
    let error = window.read(&mut [0; 16]).expect_err("server gone");
    assert!(
        RangeError::find(&error).is_some_and(RangeError::is_unreachable),
        "{error}"
    );

    let _ = std::fs::remove_dir_all(dir);
}
