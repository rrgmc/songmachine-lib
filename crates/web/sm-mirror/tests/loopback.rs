//! The server and the client against each other, on loopback only.

use std::collections::BTreeMap;
use std::net::Ipv4Addr;
use std::path::{Path, PathBuf};

use axum::Router;
use axum::routing::get;
use sm_mirror::{Error, Manifest, Report, sync};

/// An axum server on its own runtime, on `127.0.0.1` and a random port.
struct Server {
    runtime: Option<tokio::runtime::Runtime>,
    base: String,
}

impl Server {
    fn start(app: Router) -> Self {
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
        runtime.spawn(async move { axum::serve(listener, app).await });
        Self {
            runtime: Some(runtime),
            base: format!("http://{addr}"),
        }
    }

    /// A server mirroring `dir` under `/lib`.
    fn mirroring(dir: &Path) -> Self {
        Self::start(Router::new().nest("/lib", sm_mirror::router(dir.to_path_buf())))
    }

    fn manifest_url(&self) -> String {
        format!("{}/lib/manifest.json", self.base)
    }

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
    let dir = std::env::temp_dir().join(format!("sm-mirror-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("served")).expect("scratch");
    dir
}

fn put(dir: &Path, name: &str, contents: &[u8]) {
    let path = dir.join(name);
    std::fs::create_dir_all(path.parent().expect("parent")).expect("folder");
    std::fs::write(path, contents).expect("write");
}

/// Every file under `dir`, by `/`-separated name, with its contents.
fn contents(dir: &Path) -> BTreeMap<String, Vec<u8>> {
    fn walk(dir: &Path, prefix: &str, out: &mut BTreeMap<String, Vec<u8>>) {
        for child in std::fs::read_dir(dir).expect("read folder") {
            let child = child.expect("entry");
            let name = format!("{prefix}{}", child.file_name().to_string_lossy());
            if child.file_type().expect("type").is_dir() {
                walk(&child.path(), &format!("{name}/"), out);
            } else {
                out.insert(name, std::fs::read(child.path()).expect("read"));
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(dir, "", &mut out);
    out
}

fn names(list: &[&str]) -> Vec<String> {
    list.iter().map(|name| (*name).to_owned()).collect()
}

/// A served folder and a copy synced to it once.
fn synced(name: &str) -> (PathBuf, PathBuf, Server) {
    let root = scratch(name);
    let served = root.join("served");
    let copy = root.join("copy");
    put(&served, "a.zip", b"first pack");
    put(&served, "nested/b c.zip", b"second pack");
    let server = Server::mirroring(&served);
    sync(&server.manifest_url(), &copy).expect("first sync");
    (served, copy, server)
}

#[test]
fn the_first_sync_copies_every_file() {
    let root = scratch("first");
    let served = root.join("served");
    let copy = root.join("copy");
    put(&served, "a.zip", b"first pack");
    put(&served, "nested/b c.zip", b"second pack");
    let server = Server::mirroring(&served);

    let report = sync(&server.manifest_url(), &copy).expect("sync");
    assert_eq!(report.added, names(&["a.zip", "nested/b c.zip"]));
    assert!(report.replaced.is_empty() && report.removed.is_empty());
    assert_eq!(contents(&copy), contents(&served));

    let again = sync(&server.manifest_url(), &copy).expect("second sync");
    assert!(again.is_unchanged(), "{again:?}");
}

#[test]
fn a_changed_file_is_replaced() {
    let (served, copy, server) = synced("changed");
    put(&served, "a.zip", b"the same pack, sent again");

    let report = sync(&server.manifest_url(), &copy).expect("sync");
    assert_eq!(
        report,
        Report {
            replaced: names(&["a.zip"]),
            ..Report::default()
        }
    );
    assert_eq!(contents(&copy), contents(&served));
}

#[test]
fn a_file_the_server_no_longer_lists_is_removed() {
    let (served, copy, server) = synced("removed");
    std::fs::remove_file(served.join("nested/b c.zip")).expect("remove");
    put(&copy, "stray.txt", b"not the server's");

    let report = sync(&server.manifest_url(), &copy).expect("sync");
    assert_eq!(report.removed, names(&["nested/b c.zip", "stray.txt"]));
    assert!(report.added.is_empty() && report.replaced.is_empty());
    assert_eq!(contents(&copy), contents(&served));
    assert!(
        !copy.join("nested").exists(),
        "an emptied folder is removed"
    );
}

#[test]
fn an_unreachable_server_leaves_the_folder_untouched() {
    let (served, copy, mut server) = synced("unreachable");
    let url = server.manifest_url();
    server.stop();
    std::fs::remove_file(served.join("a.zip")).expect("remove");
    let before = contents(&copy);

    let error = sync(&url, &copy).expect_err("no server");
    assert!(error.is_unreachable(), "{error}");
    assert_eq!(contents(&copy), before);
}

#[test]
fn a_served_folder_that_is_gone_is_not_an_empty_list() {
    let (served, copy, server) = synced("gone");
    std::fs::remove_dir_all(&served).expect("remove");
    let before = contents(&copy);

    let error = sync(&server.manifest_url(), &copy).expect_err("no folder");
    assert!(
        matches!(error, Error::Status { status: 404, .. }),
        "{error}"
    );
    assert_eq!(contents(&copy), before);
}

#[test]
fn a_name_that_escapes_the_folder_is_refused() {
    let root = scratch("escape");
    let copy = root.join("copy");
    put(&copy, "kept.zip", b"kept");
    let json = r#"{"files":[{"name":"../evil.txt","size":4,"sha256":"0000000000000000000000000000000000000000000000000000000000000000"}]}"#;
    let server = Server::start(Router::new().route(
        "/lib/manifest.json",
        get(move || async move { ([("content-type", "application/json")], json) }),
    ));

    let error = sync(&server.manifest_url(), &copy).expect_err("escaping name");
    assert!(matches!(error, Error::Manifest { .. }), "{error}");
    assert!(!root.join("evil.txt").exists());
    assert_eq!(
        contents(&copy),
        BTreeMap::from([("kept.zip".to_owned(), b"kept".to_vec())])
    );
}

#[test]
fn the_server_does_not_serve_outside_its_folder() {
    let root = scratch("serve-escape");
    let served = root.join("served");
    put(&root, "secret.txt", b"secret");
    put(&served, "a.zip", b"pack");
    let server = Server::mirroring(&served);

    for path in [
        "files/..%2Fsecret.txt",
        "files/a.zip%5C..%5C..%5Csecret.txt",
    ] {
        let url = format!("{}/lib/{path}", server.base);
        let response = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .build()
            .new_agent()
            .get(&url)
            .call()
            .expect("answer");
        assert_eq!(response.status(), 404, "{url}");
    }
}

#[test]
fn a_corrupted_download_is_refused_and_nothing_changes() {
    let (served, copy, _server) = synced("corrupt");
    put(&served, "a.zip", b"a new pack");
    put(&served, "new.zip", b"another new pack");
    let manifest = Manifest::of_dir(&served).expect("manifest");
    // The manifest says one thing, the files another.
    let wrong = served.with_file_name("wrong");
    put(&wrong, "a.zip", b"a new pac!");
    put(&wrong, "new.zip", b"another new pack");
    let files = wrong.clone();
    let server = Server::start(
        Router::new()
            .route(
                "/lib/manifest.json",
                get(move || {
                    let manifest = manifest.clone();
                    async move { axum::Json(manifest) }
                }),
            )
            .route(
                "/lib/files/{*name}",
                get(
                    move |axum::extract::Path(name): axum::extract::Path<String>,
                          headers: axum::http::HeaderMap| {
                        let dir = files.clone();
                        async move { sm_mirror::serve_entry(dir, &name, &headers).await }
                    },
                ),
            ),
    );
    put(&copy, "stray.txt", b"would be removed");
    let before = contents(&copy);

    let error = sync(&server.manifest_url(), &copy).expect_err("corrupt");
    assert!(
        matches!(&error, Error::Corrupt { name, what: "checksum" } if name == "a.zip"),
        "{error}"
    );
    assert_eq!(
        contents(&copy),
        before,
        "no file replaced, removed or left behind"
    );
}
