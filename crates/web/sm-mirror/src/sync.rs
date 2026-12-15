//! The client half: one folder brought in step with a server's manifest.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use sha2::{Digest, Sha256};

use crate::manifest::{Entry, Manifest, hash_file, hex};
use crate::name::{is_valid_name, join};
use crate::TEMP_PREFIX;

/// Why a sync did not happen.
///
/// Every variant but [`Error::Io`] during the final renames means the destination folder was left
/// exactly as it was.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The server did not answer, or stopped answering part-way.
    #[error("{url} could not be reached: {source}")]
    Unreachable {
        /// The URL asked for.
        url: String,
        /// What the transport said.
        #[source]
        source: Box<dyn std::error::Error + Send + Sync>,
    },
    /// The server answered with something other than `200`.
    #[error("{url} answered {status}")]
    Status {
        /// The URL asked for.
        url: String,
        /// The status it answered.
        status: u16,
    },
    /// The manifest could not be read, or lists a name that cannot be mirrored.
    #[error("the manifest at {url} cannot be used: {message}")]
    Manifest {
        /// The manifest's URL.
        url: String,
        /// What was wrong with it.
        message: String,
    },
    /// A downloaded file did not match the manifest's size or checksum.
    #[error("{name} did not match the manifest's {what}")]
    Corrupt {
        /// The file's name in the manifest.
        name: String,
        /// `size` or `checksum`.
        what: &'static str,
    },
    /// The destination folder could not be read or written.
    #[error("{}: {source}", path.display())]
    Io {
        /// The path that failed.
        path: PathBuf,
        /// What the file system said.
        #[source]
        source: io::Error,
    },
}

impl Error {
    /// Whether the server did not answer at all, as against answering wrongly.
    #[must_use]
    pub fn is_unreachable(&self) -> bool {
        matches!(self, Self::Unreachable { .. })
    }

    fn io(path: &Path, source: io::Error) -> Self {
        Self::Io {
            path: path.to_path_buf(),
            source,
        }
    }

    fn transport(url: &str, error: ureq::Error) -> Self {
        Self::Unreachable {
            url: url.to_owned(),
            source: Box::new(error),
        }
    }

    fn manifest(url: &str, message: impl Into<String>) -> Self {
        Self::Manifest {
            url: url.to_owned(),
            message: message.into(),
        }
    }
}

/// What a sync changed, each list sorted by name.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Report {
    /// Files the folder did not have.
    pub added: Vec<String>,
    /// Files whose size or checksum differed, now replaced.
    pub replaced: Vec<String>,
    /// Files the server no longer lists, now deleted.
    pub removed: Vec<String>,
}

impl Report {
    /// Whether the folder was already in step.
    #[must_use]
    pub fn is_unchanged(&self) -> bool {
        self.added.is_empty() && self.replaced.is_empty() && self.removed.is_empty()
    }
}

/// How a [`Mirror`] talks to the server.
#[derive(Debug, Clone)]
pub struct Options {
    /// How long to wait for a connection.
    pub connect_timeout: Duration,
    /// How long to wait for an answer's headers, once connected. A body is not limited in time.
    pub response_timeout: Duration,
    /// Headers sent with every request, a read token for instance.
    pub headers: Vec<(String, String)>,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            connect_timeout: Duration::from_secs(5),
            response_timeout: Duration::from_secs(30),
            headers: Vec::new(),
        }
    }
}

/// A client that syncs folders to servers' manifests.
#[derive(Debug, Clone)]
pub struct Mirror {
    agent: ureq::Agent,
    headers: Vec<(String, String)>,
}

impl Default for Mirror {
    fn default() -> Self {
        Self::new()
    }
}

/// Syncs `dest` to the manifest at `manifest_url` with a default [`Mirror`]. See [`Mirror::sync`].
pub fn sync(manifest_url: &str, dest: &Path) -> Result<Report, Error> {
    Mirror::new().sync(manifest_url, dest)
}

/// The URL of the file `name` beside the manifest at `manifest_url`: the manifest URL's last
/// segment, and any query, replaced by `files/<name>`, each part of the name percent-encoded.
#[must_use]
pub fn file_url(manifest_url: &str, name: &str) -> String {
    let path = manifest_url
        .split(['?', '#'])
        .next()
        .unwrap_or(manifest_url);
    let base = &path[..path.rfind('/').map_or(0, |i| i + 1)];
    let mut url = format!("{base}files/");
    for byte in name.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~' | b'/') {
            url.push(char::from(byte));
        } else {
            url.push_str(&format!("%{byte:02X}"));
        }
    }
    url
}

impl Mirror {
    /// A client with default [`Options`].
    #[must_use]
    pub fn new() -> Self {
        Self::with_options(Options::default())
    }

    /// A client with the given options.
    #[must_use]
    pub fn with_options(options: Options) -> Self {
        let agent = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .timeout_connect(Some(options.connect_timeout))
            .timeout_recv_response(Some(options.response_timeout))
            .build()
            .new_agent();
        Self {
            agent,
            headers: options.headers,
        }
    }

    /// Brings `dest` in step with the manifest at `manifest_url`.
    ///
    /// The manifest is fetched and checked first: every name must pass [`crate::is_valid_name`],
    /// appear once, and not be a folder of another. Then every file the folder lacks, or holds
    /// with a different size or checksum, is downloaded into a temporary file in `dest` and
    /// checked against the manifest. Only when every download has checked out are the files the
    /// manifest no longer lists deleted and the new ones renamed into place. Folders a deletion
    /// leaves empty are removed; `dest` is created if it is not there.
    ///
    /// Any failure before that last step, the server not answering included, leaves `dest`
    /// exactly as it was. A failure to delete or rename during it is [`Error::Io`], with what had
    /// already been done left done.
    pub fn sync(&self, manifest_url: &str, dest: &Path) -> Result<Report, Error> {
        let manifest = self.fetch_manifest(manifest_url)?;

        std::fs::create_dir_all(dest).map_err(|e| Error::io(dest, e))?;
        let local = local_files(dest)?;
        let listed: BTreeSet<&str> = manifest.files.iter().map(|e| e.name.as_str()).collect();

        let mut wanted = Vec::new();
        for entry in &manifest.files {
            match local.get(&entry.name) {
                None => wanted.push((entry, false)),
                Some(path) => {
                    let (size, sha256) = hash_file(path).map_err(|e| Error::io(path, e))?;
                    if size != entry.size || sha256 != entry.sha256 {
                        wanted.push((entry, true));
                    }
                }
            }
        }

        let mut temps: Vec<(PathBuf, &Entry, bool)> = Vec::new();
        for (n, (entry, replacing)) in wanted.into_iter().enumerate() {
            let temp = dest.join(format!("{TEMP_PREFIX}{}-{n}.part", std::process::id()));
            if let Err(error) = self.download(manifest_url, entry, &temp) {
                let _ = std::fs::remove_file(&temp);
                for (temp, _, _) in &temps {
                    let _ = std::fs::remove_file(temp);
                }
                return Err(error);
            }
            temps.push((temp, entry, replacing));
        }

        let mut report = Report::default();
        let result = commit(dest, &local, &listed, &temps, &mut report);
        if result.is_err() {
            for (temp, _, _) in &temps {
                let _ = std::fs::remove_file(temp);
            }
        }
        result.map(|()| report)
    }

    fn get(&self, url: &str) -> Result<ureq::http::Response<ureq::Body>, Error> {
        let mut request = self.agent.get(url);
        for (name, value) in &self.headers {
            request = request.header(name, value);
        }
        let response = request.call().map_err(|e| Error::transport(url, e))?;
        if response.status() != 200 {
            return Err(Error::Status {
                url: url.to_owned(),
                status: response.status().as_u16(),
            });
        }
        Ok(response)
    }

    fn fetch_manifest(&self, url: &str) -> Result<Manifest, Error> {
        let mut response = self.get(url)?;
        let mut body = Vec::new();
        response
            .body_mut()
            .as_reader()
            .read_to_end(&mut body)
            .map_err(|e| Error::Unreachable {
                url: url.to_owned(),
                source: Box::new(e),
            })?;
        let manifest: Manifest =
            serde_json::from_slice(&body).map_err(|e| Error::manifest(url, e.to_string()))?;
        check(&manifest).map_err(|message| Error::manifest(url, message))?;
        Ok(manifest)
    }

    fn download(&self, manifest_url: &str, entry: &Entry, temp: &Path) -> Result<(), Error> {
        let url = file_url(manifest_url, &entry.name);
        let mut response = self.get(&url)?;
        let mut reader = response.body_mut().as_reader();
        let mut file = File::create(temp).map_err(|e| Error::io(temp, e))?;
        let mut digest = Sha256::new();
        let mut size = 0u64;
        let mut buf = vec![0; 64 * 1024];
        loop {
            let n = reader.read(&mut buf).map_err(|e| Error::Unreachable {
                url: url.clone(),
                source: Box::new(e),
            })?;
            if n == 0 {
                break;
            }
            size += n as u64;
            if size > entry.size {
                return Err(corrupt(entry, "size"));
            }
            digest.update(&buf[..n]);
            file.write_all(&buf[..n]).map_err(|e| Error::io(temp, e))?;
        }
        file.sync_all().map_err(|e| Error::io(temp, e))?;
        if size != entry.size {
            return Err(corrupt(entry, "size"));
        }
        if hex(&digest.finalize()) != entry.sha256 {
            return Err(corrupt(entry, "checksum"));
        }
        Ok(())
    }
}

fn corrupt(entry: &Entry, what: &'static str) -> Error {
    Error::Corrupt {
        name: entry.name.clone(),
        what,
    }
}

/// Deletes what the manifest no longer lists, then renames the downloads into place.
fn commit(
    dest: &Path,
    local: &BTreeMap<String, PathBuf>,
    listed: &BTreeSet<&str>,
    temps: &[(PathBuf, &Entry, bool)],
    report: &mut Report,
) -> Result<(), Error> {
    for (name, path) in local {
        if listed.contains(name.as_str()) {
            continue;
        }
        std::fs::remove_file(path).map_err(|e| Error::io(path, e))?;
        if !name.starts_with(TEMP_PREFIX) {
            report.removed.push(name.clone());
        }
        let mut parent = path.parent();
        while let Some(dir) = parent {
            if dir == dest || std::fs::remove_dir(dir).is_err() {
                break;
            }
            parent = dir.parent();
        }
    }
    for (temp, entry, replacing) in temps {
        let target = join(dest, &entry.name);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(|e| Error::io(parent, e))?;
        }
        std::fs::rename(temp, &target).map_err(|e| Error::io(&target, e))?;
        if *replacing {
            report.replaced.push(entry.name.clone());
        } else {
            report.added.push(entry.name.clone());
        }
    }
    report.added.sort();
    report.replaced.sort();
    Ok(())
}

/// Checks that every name can be mirrored, appears once, and is not a folder of another.
fn check(manifest: &Manifest) -> Result<(), String> {
    let mut names = BTreeSet::new();
    for entry in &manifest.files {
        if !is_valid_name(&entry.name) {
            return Err(format!("{:?} is not a name inside the folder", entry.name));
        }
        if entry.sha256.len() != 64 || !entry.sha256.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(format!("{:?} has no SHA-256", entry.name));
        }
        if !names.insert(entry.name.as_str()) {
            return Err(format!("{:?} is listed twice", entry.name));
        }
    }
    for name in &names {
        let mut end = 0;
        while let Some(i) = name[end..].find('/') {
            end += i;
            if names.contains(&name[..end]) {
                return Err(format!("{:?} is both a file and a folder", &name[..end]));
            }
            end += 1;
        }
    }
    Ok(())
}

/// Every file under `dir` that is not a folder, by its `/`-separated name, temporary files and
/// names the manifest could never list included, so that a sync can remove them.
fn local_files(dir: &Path) -> Result<BTreeMap<String, PathBuf>, Error> {
    let mut files = BTreeMap::new();
    collect(dir, "", &mut files)?;
    Ok(files)
}

fn collect(dir: &Path, prefix: &str, files: &mut BTreeMap<String, PathBuf>) -> Result<(), Error> {
    let children = std::fs::read_dir(dir).map_err(|e| Error::io(dir, e))?;
    for child in children {
        let child = child.map_err(|e| Error::io(dir, e))?;
        let path = child.path();
        let kind = child.file_type().map_err(|e| Error::io(&path, e))?;
        let Some(part) = child.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        let name = format!("{prefix}{part}");
        if kind.is_dir() {
            collect(&path, &format!("{name}/"), files)?;
        } else {
            files.insert(name, path);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{check, file_url};
    use crate::{Entry, Manifest};

    fn manifest(names: &[&str]) -> Manifest {
        Manifest {
            files: names
                .iter()
                .map(|name| Entry {
                    name: (*name).to_owned(),
                    size: 0,
                    sha256: "0".repeat(64),
                })
                .collect(),
        }
    }

    #[test]
    fn file_urls_sit_beside_the_manifest() {
        assert_eq!(
            file_url("http://h:1/lib/manifest.json?t=1", "a b/c.zip"),
            "http://h:1/lib/files/a%20b/c.zip"
        );
    }

    #[test]
    fn a_name_that_is_also_a_folder_is_refused() {
        assert!(check(&manifest(&["a", "b/c", "b/d"])).is_ok());
        assert!(check(&manifest(&["a", "a/b"])).is_err());
        assert!(check(&manifest(&["a", "a"])).is_err());
        assert!(check(&manifest(&["../a"])).is_err());
    }
}
