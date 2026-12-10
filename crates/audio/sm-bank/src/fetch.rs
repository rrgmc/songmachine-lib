//! Downloading, verifying, extracting, and installing SoundFont banks over HTTPS.

use std::fs::{self, File};
use std::io::{self, BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use crate::catalog::CatalogBank;
use crate::digest::{self, CHUNK, Hasher};

/// Smallest step between throttled progress reports (256 KiB).
const MIN_REPORT_STEP: u64 = 256 * 1024;

/// What can go wrong downloading, verifying, or installing a bank.
#[derive(Debug, thiserror::Error)]
pub enum BankError {
    /// Network failure, unexpected HTTP status, or implausible Content-Length.
    #[error("download failed: {0}")]
    Download(String),
    /// A file's digest or size did not match its pinned value.
    #[error("{what} did not match its pinned digest")]
    Mismatch {
        /// Which file failed verification (`"the archive"` or `"the bank file"`).
        what: &'static str,
        /// Full human-readable detail including expected and computed digests when available.
        detail: String,
    },
    /// The archive could not be read or lacks the expected member.
    #[error("archive error: {0}")]
    Archive(String),
    /// Local file I/O failed.
    #[error("file error: {0}")]
    Io(#[from] io::Error),
    /// The cancel flag was set.
    #[error("cancelled")]
    Cancelled,
}

/// Progress reported during [`install`] or [`install_from_archive`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Progress {
    /// Bytes of the archive received so far, of `total`.
    Downloading {
        /// Bytes received so far.
        done: u64,
        /// Total bytes expected.
        total: u64,
    },
    /// Checking the archive's digest.
    VerifyingArchive,
    /// Bytes of the `.sf2` extracted so far, of `total`.
    Extracting {
        /// Bytes extracted so far.
        done: u64,
        /// Total bytes expected.
        total: u64,
    },
    /// Checking the `.sf2`'s digest.
    VerifyingMember,
}

/// Description of an archive-hosted SoundFont for [`installed`], [`install`], and
/// [`install_from_archive`].
#[derive(Debug, Clone, Copy)]
pub struct ArchiveBank {
    /// Stable identifier used for temporary and marker filenames (e.g. `"colombogmgs2-17.11"`).
    pub id: &'static str,
    /// Human-readable display name.
    pub name: &'static str,
    /// Direct HTTPS URL of the zip archive.
    pub url: &'static str,
    /// Exact byte size of the archive.
    pub archive_bytes: u64,
    /// Pinned SHA-256 of the archive, lowercase hex.
    pub archive_sha256: &'static str,
    /// Filename of the `.sf2` member inside the archive and on disk.
    pub member: &'static str,
    /// Exact byte size of the `.sf2` member.
    pub member_bytes: u64,
    /// Pinned SHA-256 of the `.sf2` member, lowercase hex.
    pub member_sha256: &'static str,
    /// License summary shown beside the download offer.
    pub license: &'static str,
}

/// Colombo GM GS2 Vanilla 17.11 as an [`ArchiveBank`], matching the compiled catalog entry.
pub const COLOMBO_ARCHIVE: ArchiveBank = ArchiveBank {
    id: "colombogmgs2-17.11",
    name: "ColomboGMGS2 Vanilla 17.11",
    url: "https://github.com/rrgmc/songmachine-lib/releases/download/bank-colombogmgs2-17.11/ColomboGMGS2_VANILLA.zip",
    archive_bytes: 237_967_501,
    archive_sha256: "5ed5ba3516bcc139d4c9e3854338c892510e8d6f34a40fb2a9b423692eff411a",
    member: "ColomboGMGS2_Vanilla.sf2",
    member_bytes: 274_474_922,
    member_sha256: "6a3197ad7d6d9528f204c683316aaed2b9b09db562833653bfe21a7ab1521dbb",
    license: "CC-BY-SA 4.0, claimed in the file; its credits name other banks among its sample sources",
};

/// Builds a `ureq::Agent` configured for bank downloads (HTTPS-only with reasonable timeouts).
#[must_use]
pub fn http_agent(user_agent: Option<&str>) -> ureq::Agent {
    // `ring` is deprecated in rustls 0.23.48 in favor of `aws-lc-rs`, but `aws-lc-sys` breaks on
    // Windows MSVC (NASM include paths) and Android NDK builds, so we stay on `ring`.
    #[allow(deprecated)]
    let _ = rustls::crypto::ring::default_provider().install_default();
    let mut builder = ureq::Agent::config_builder()
        .https_only(true)
        .timeout_connect(Some(Duration::from_secs(30)))
        .timeout_recv_response(Some(Duration::from_secs(60)))
        .timeout_per_read(Some(Duration::from_secs(60)));
    if let Some(ua) = user_agent {
        builder = builder.user_agent(ua);
    }
    builder.build().into()
}

/// Streams `url` to `part`, verifying `Content-Length` against `expected_bytes` (with
/// [`digest::SIZE_SLACK`]) and checking `digest` if non-empty.
///
/// `on_progress` receives `(done, total)` where `total` is the server's `Content-Length` if
/// provided, else `expected_bytes`. On error, `part` is removed.
#[allow(clippy::too_many_arguments)]
pub fn download_to_part(
    url: &str,
    part: &Path,
    digest_pin: &str,
    expected_bytes: u64,
    user_agent: Option<&str>,
    app_name: &str,
    mut on_progress: impl FnMut(u64, u64),
    cancel: Option<&AtomicBool>,
) -> Result<(), String> {
    let response = http_agent(user_agent)
        .get(url)
        .call()
        .map_err(|error| format!("could not reach {url}: {error}"))?;

    let claimed = response.body().content_length();
    if let Some(claimed) = claimed
        && !digest::size_is_plausible(claimed, expected_bytes)
    {
        return Err(format!(
            "the server offered {claimed} bytes where about {expected_bytes} were expected; \
             refusing before downloading it"
        ));
    }
    let total = claimed.unwrap_or(expected_bytes);
    on_progress(0, total);

    let file = File::create(part)
        .map_err(|error| format!("{} cannot be written: {error}", part.display()))?;
    let guard = Cleanup::new(part);
    let mut writer = BufWriter::new(file);
    let mut reader = response.into_body().into_reader();
    let mut hasher = Hasher::for_digest(digest_pin);
    let mut buffer = vec![0u8; CHUNK];
    let mut done: u64 = 0;

    loop {
        if cancel.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
            return Err("cancelled".to_owned());
        }
        let read = match reader.read(&mut buffer) {
            Ok(0) => break,
            Ok(n) => n,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(format!("the download stopped: {error}")),
        };
        hasher.update(&buffer[..read]);
        writer
            .write_all(&buffer[..read])
            .map_err(|error| format!("could not write {}: {error}", part.display()))?;
        done += read as u64;
        on_progress(done, total);
    }
    writer
        .flush()
        .map_err(|error| format!("could not finish writing {}: {error}", part.display()))?;
    drop(writer);

    if !digest_pin.is_empty() {
        let got = hasher.finish();
        if !digest::matches(&got, digest_pin) {
            return Err(digest::mismatch(
                digest_pin,
                &got,
                app_name,
                "Nothing was installed.",
            ));
        }
    }
    guard.keep();
    Ok(())
}

/// Fetches a [`CatalogBank`] into `dir`, verifies and extracts it if archived, and hands the
/// temporary `.part` path and final destination path to `finish` (which can validate/load the
/// SoundFont before renaming it into place).
///
/// Sweeps leftover `.part` files in `dir` first and cleans up temporary files on any failure.
#[allow(clippy::too_many_arguments)]
pub fn fetch_catalog_bank<T>(
    dir: &Path,
    bank: &CatalogBank,
    user_agent: Option<&str>,
    app_name: &str,
    on_progress: impl FnMut(u64, u64),
    cancel: Option<&AtomicBool>,
    finish: impl FnOnce(&Path, &Path) -> Result<T, String>,
) -> Result<T, String> {
    let url = bank.url.ok_or_else(|| {
        format!(
            "{} has to be downloaded by hand from {}",
            bank.name,
            bank.page.unwrap_or("its own site")
        )
    })?;
    let bank_digest = bank
        .digest
        .ok_or_else(|| format!("{} is not pinned by a digest", bank.name))?;

    fs::create_dir_all(dir)
        .map_err(|error| format!("{} cannot be written to: {error}", dir.display()))?;
    digest::sweep_parts(dir);

    let final_path = dir.join(bank.name);
    match bank.archive {
        None => {
            let part = dir.join(digest::part_name(bank.name));
            let result = download_to_part(
                url,
                &part,
                bank_digest,
                bank.bytes,
                user_agent,
                app_name,
                on_progress,
                cancel,
            )
            .and_then(|()| finish(&part, &final_path));
            if result.is_err() {
                let _ = fs::remove_file(&part);
            }
            result
        }
        Some(archive_name) => {
            let member = bank.member.ok_or_else(|| {
                format!(
                    "{} is published inside {archive_name} but no member is named",
                    bank.name
                )
            })?;
            let archive_part = dir.join(digest::part_name(archive_name));
            let extracted_part = dir.join(digest::part_name(bank.name));
            let expected_archive = bank.archive_bytes.unwrap_or(bank.bytes);
            let result = download_to_part(
                url,
                &archive_part,
                bank.archive_digest.unwrap_or(""),
                expected_archive,
                user_agent,
                app_name,
                on_progress,
                cancel,
            )
            .and_then(|()| {
                digest::extract_member_with(
                    &archive_part,
                    member,
                    &extracted_part,
                    bank_digest,
                    CHUNK,
                    None,
                    None,
                    cancel,
                )
            })
            .and_then(|()| finish(&extracted_part, &final_path));
            let _ = fs::remove_file(&archive_part);
            if result.is_err() {
                let _ = fs::remove_file(&extracted_part);
            }
            result
        }
    }
}

/// Returns the installed `.sf2` path if `dir` holds a verified installation of `bank`.
///
/// Cheap: checks the `.installed` marker and the `.sf2` file's byte length, not its full hash.
#[must_use]
pub fn installed(dir: &Path, bank: &ArchiveBank) -> Option<PathBuf> {
    let files = Files::new(dir, bank);
    let marker = fs::read_to_string(&files.marker).ok()?;
    if marker.trim() != marker_text(bank).trim() {
        return None;
    }
    let len = fs::metadata(&files.member).ok()?.len();
    (len == bank.member_bytes).then_some(files.member)
}

/// Downloads, verifies, extracts, and installs `bank` into `dir`, returning the `.sf2` path.
///
/// Blocking: run on a worker thread. Returns immediately if already installed, and reuses a
/// previously verified archive in `dir` if extraction was interrupted.
pub fn install(
    dir: &Path,
    bank: &ArchiveBank,
    user_agent: Option<&str>,
    progress: &dyn Fn(Progress),
    cancel: &AtomicBool,
) -> Result<PathBuf, BankError> {
    fs::create_dir_all(dir)?;
    if let Some(path) = installed(dir, bank) {
        return Ok(path);
    }
    let files = Files::new(dir, bank);

    let mut have_archive = false;
    if files.archive.exists() {
        progress(Progress::VerifyingArchive);
        match verify_file(
            &files.archive,
            bank.archive_bytes,
            bank.archive_sha256,
            cancel,
        ) {
            Ok(()) => have_archive = true,
            Err(BankError::Mismatch { .. }) => {
                tracing::warn!("discarding a stored archive that no longer matches its digest");
                fs::remove_file(&files.archive)?;
            }
            Err(e) => return Err(e),
        }
    }
    if !have_archive {
        download_archive(bank, &files, user_agent, progress, cancel)?;
    }

    let path = extract_archive(bank, &files, &files.archive, progress, cancel)?;
    if let Err(e) = fs::remove_file(&files.archive) {
        tracing::warn!("could not delete the archive after installing: {e}");
    }
    Ok(path)
}

/// Like [`install`], from a local archive file instead of the network.
///
/// The caller's archive is verified identically to a download and is never deleted.
pub fn install_from_archive(
    dir: &Path,
    bank: &ArchiveBank,
    archive: &Path,
    progress: &dyn Fn(Progress),
    cancel: &AtomicBool,
) -> Result<PathBuf, BankError> {
    fs::create_dir_all(dir)?;
    progress(Progress::VerifyingArchive);
    verify_file(archive, bank.archive_bytes, bank.archive_sha256, cancel)?;
    extract_archive(bank, &Files::new(dir, bank), archive, progress, cancel)
}

struct Files {
    archive_part: PathBuf,
    archive: PathBuf,
    member_part: PathBuf,
    member: PathBuf,
    marker: PathBuf,
}

impl Files {
    fn new(dir: &Path, bank: &ArchiveBank) -> Self {
        Self {
            archive_part: dir.join(format!("{}.zip.part", bank.id)),
            archive: dir.join(format!("{}.zip", bank.id)),
            member_part: dir.join(format!("{}.sf2.part", bank.id)),
            member: dir.join(bank.member),
            marker: dir.join(format!("{}.installed", bank.id)),
        }
    }
}

fn marker_text(bank: &ArchiveBank) -> String {
    format!("{}\n{}\n", bank.member_sha256, bank.member_bytes)
}

struct Cleanup<'a> {
    path: &'a Path,
    armed: bool,
}

impl<'a> Cleanup<'a> {
    fn new(path: &'a Path) -> Self {
        Self { path, armed: true }
    }

    fn keep(mut self) {
        self.armed = false;
    }
}

impl Drop for Cleanup<'_> {
    fn drop(&mut self) {
        if self.armed
            && let Err(e) = fs::remove_file(self.path)
            && e.kind() != io::ErrorKind::NotFound
        {
            tracing::warn!(path = %self.path.display(), %e, "could not delete temporary file");
        }
    }
}

struct Throttle {
    step: u64,
    next: u64,
}

impl Throttle {
    fn new(total: u64) -> Self {
        Self {
            step: (total / 100).max(MIN_REPORT_STEP),
            next: 0,
        }
    }

    fn due(&mut self, done: u64) -> bool {
        if done >= self.next {
            self.next = done + self.step;
            true
        } else {
            false
        }
    }
}

fn check_cancel(cancel: &AtomicBool) -> Result<(), BankError> {
    if cancel.load(Ordering::Relaxed) {
        Err(BankError::Cancelled)
    } else {
        Ok(())
    }
}

fn remove_if_present(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

fn download_archive(
    bank: &ArchiveBank,
    files: &Files,
    user_agent: Option<&str>,
    progress: &dyn Fn(Progress),
    cancel: &AtomicBool,
) -> Result<(), BankError> {
    let total = bank.archive_bytes;
    progress(Progress::Downloading { done: 0, total });
    check_cancel(cancel)?;

    let response = http_agent(user_agent)
        .get(bank.url)
        .call()
        .map_err(|e| BankError::Download(e.to_string()))?;
    if let Some(len) = response.body().content_length()
        && len != total
    {
        return Err(BankError::Download(format!(
            "the server offers {len} bytes, expected {total}"
        )));
    }
    let mut body = response.into_body().into_reader();

    let mut out = File::create(&files.archive_part)?;
    let guard = Cleanup::new(&files.archive_part);
    let mut hasher = Hasher::for_digest(bank.archive_sha256);
    let mut buf = vec![0u8; CHUNK];
    let mut done = 0u64;
    let mut throttle = Throttle::new(total);
    throttle.due(0);
    loop {
        check_cancel(cancel)?;
        let n = match body.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(BankError::Download(e.to_string())),
        };
        done += n as u64;
        if done > total {
            return Err(BankError::Mismatch {
                what: "the archive",
                detail: format!("archive exceeded expected {total} bytes"),
            });
        }
        hasher.update(&buf[..n]);
        out.write_all(&buf[..n])?;
        if throttle.due(done) {
            progress(Progress::Downloading { done, total });
        }
    }
    progress(Progress::Downloading { done, total });
    out.sync_all()?;
    drop(out);

    progress(Progress::VerifyingArchive);
    let got = hasher.finish();
    if done != total || !digest::matches(&got, bank.archive_sha256) {
        return Err(BankError::Mismatch {
            what: "the archive",
            detail: format!("expected {}, got {got}", bank.archive_sha256),
        });
    }
    fs::rename(&files.archive_part, &files.archive)?;
    guard.keep();
    Ok(())
}

fn verify_file(
    path: &Path,
    bytes: u64,
    sha256: &str,
    cancel: &AtomicBool,
) -> Result<(), BankError> {
    if fs::metadata(path)?.len() != bytes {
        return Err(BankError::Mismatch {
            what: "the archive",
            detail: format!("file size did not match expected {bytes} bytes"),
        });
    }
    let mut file = File::open(path)?;
    let mut hasher = Hasher::for_digest(sha256);
    let mut buf = vec![0u8; CHUNK];
    loop {
        check_cancel(cancel)?;
        let n = match file.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e.into()),
        };
        hasher.update(&buf[..n]);
    }
    let got = hasher.finish();
    if !digest::matches(&got, sha256) {
        return Err(BankError::Mismatch {
            what: "the archive",
            detail: format!("expected {sha256}, got {got}"),
        });
    }
    Ok(())
}

fn extract_archive(
    bank: &ArchiveBank,
    files: &Files,
    archive: &Path,
    progress: &dyn Fn(Progress),
    cancel: &AtomicBool,
) -> Result<PathBuf, BankError> {
    let total = bank.member_bytes;
    progress(Progress::Extracting { done: 0, total });
    check_cancel(cancel)?;

    let mut zip = zip::ZipArchive::new(File::open(archive)?)
        .map_err(|e| BankError::Archive(e.to_string()))?;
    let entry = zip
        .by_name(bank.member)
        .map_err(|e| BankError::Archive(format!("{}: {e}", bank.member)))?;
    let mut entry = entry.take(total + 1);

    let mut out = File::create(&files.member_part)?;
    let guard = Cleanup::new(&files.member_part);
    let mut hasher = Hasher::for_digest(bank.member_sha256);
    let mut buf = vec![0u8; CHUNK];
    let mut done = 0u64;
    let mut throttle = Throttle::new(total);
    throttle.due(0);
    loop {
        check_cancel(cancel)?;
        let n = match entry.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(BankError::Archive(e.to_string())),
        };
        done += n as u64;
        if done > total {
            return Err(BankError::Mismatch {
                what: "the bank file",
                detail: format!("member exceeded expected {total} bytes"),
            });
        }
        hasher.update(&buf[..n]);
        out.write_all(&buf[..n])?;
        if throttle.due(done) {
            progress(Progress::Extracting { done, total });
        }
    }
    progress(Progress::Extracting { done, total });
    out.sync_all()?;
    drop(out);

    progress(Progress::VerifyingMember);
    let got = hasher.finish();
    if done != total || !digest::matches(&got, bank.member_sha256) {
        return Err(BankError::Mismatch {
            what: "the bank file",
            detail: format!("expected {}, got {got}", bank.member_sha256),
        });
    }

    remove_if_present(&files.marker)?;
    fs::rename(&files.member_part, &files.member)?;
    guard.keep();

    let marker_part = files.marker.with_extension("installed.part");
    let marker_guard = Cleanup::new(&marker_part);
    {
        let mut f = File::create(&marker_part)?;
        f.write_all(marker_text(bank).as_bytes())?;
        f.sync_all()?;
    }
    fs::rename(&marker_part, &files.marker)?;
    marker_guard.keep();
    Ok(files.member.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("sm-bank-fetch-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("scratch dir");
        dir
    }

    fn sha256_of(bytes: &[u8]) -> String {
        let mut h = Hasher::for_digest("0");
        h.update(bytes);
        h.finish()
    }

    #[test]
    fn colombo_archive_matches_catalog_entry() {
        let row = crate::catalog::colombo();
        assert_eq!(COLOMBO_ARCHIVE.url, row.url.expect("url"));
        assert_eq!(
            COLOMBO_ARCHIVE.archive_bytes,
            row.archive_bytes.expect("archive_bytes")
        );
        assert_eq!(
            COLOMBO_ARCHIVE.archive_sha256,
            row.archive_digest.expect("archive_digest")
        );
        assert_eq!(COLOMBO_ARCHIVE.member, row.member.expect("member"));
        assert_eq!(COLOMBO_ARCHIVE.member_bytes, row.bytes);
        assert_eq!(COLOMBO_ARCHIVE.member_sha256, row.digest.expect("digest"));
    }

    #[test]
    fn install_from_archive_extracts_verifies_and_marks_installed() {
        let dir = scratch("install");
        let payload = b"fake-soundfont-bytes";
        let archive_path = dir.join("source.zip");
        {
            let mut zip = zip::ZipWriter::new(File::create(&archive_path).expect("zip"));
            zip.start_file("Test.sf2", zip::write::SimpleFileOptions::default())
                .expect("member");
            zip.write_all(payload).expect("write");
            zip.finish().expect("finish");
        }
        let archive_bytes = fs::read(&archive_path).expect("read zip");
        let bank = ArchiveBank {
            id: "test-1",
            name: "Test",
            url: "https://example.invalid/test.zip",
            archive_bytes: archive_bytes.len() as u64,
            archive_sha256: Box::leak(sha256_of(&archive_bytes).into_boxed_str()),
            member: "Test.sf2",
            member_bytes: payload.len() as u64,
            member_sha256: Box::leak(sha256_of(payload).into_boxed_str()),
            license: "MIT",
        };
        let target = dir.join("out");
        let cancel = AtomicBool::new(false);
        assert!(installed(&target, &bank).is_none());
        let path = install_from_archive(&target, &bank, &archive_path, &|_| {}, &cancel)
            .expect("installed");
        assert_eq!(fs::read(&path).expect("read"), payload);
        assert_eq!(installed(&target, &bank), Some(path));
        let _ = fs::remove_dir_all(&dir);
    }
}
