//! Digest hashing, verification, `.part` naming, and zip member extraction for SoundFont banks.

use std::fs::File;
use std::io::{self, BufReader, BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

/// How far past an expected byte count a server may claim before a download is refused unread.
///
/// This is a sanity check against error pages or redirects, not the real check (the digest is).
pub const SIZE_SLACK: u64 = 2;

/// Default read/write buffer size for downloading, hashing, and extracting (64 KiB).
pub const CHUNK: usize = 64 * 1024;

/// Whether a server-claimed `Content-Length` is close enough to `expected` to download.
///
/// `expected == 0` means no expected size was given, so any size is accepted and the digest
/// decides.
#[must_use]
pub fn size_is_plausible(claimed: u64, expected: u64) -> bool {
    expected == 0 || claimed <= expected.saturating_mul(SIZE_SLACK)
}

/// Hidden `.part` filename for an in-progress download or extraction of `name`.
#[must_use]
pub fn part_name(name: &str) -> PathBuf {
    PathBuf::from(format!(".{name}.part"))
}

/// Removes hidden `.part` files left in `dir` by an earlier interrupted download.
///
/// Matches only files whose name starts with `.` and ends with `.part`; real `.sf2` banks and
/// any other files in `dir` are left untouched.
pub fn sweep_parts(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for path in entries.flatten().map(|entry| entry.path()) {
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        if name.starts_with('.') && name.ends_with(".part") && path.is_file() {
            match std::fs::remove_file(&path) {
                Ok(()) => tracing::info!(file = %path.display(), "removed an unfinished download"),
                Err(error) => {
                    tracing::warn!(
                        file = %path.display(),
                        %error,
                        "could not remove an unfinished download"
                    );
                }
            }
        }
    }
}

/// Streaming hash supporting bare SHA-256 hex, `sha1:`-prefixed SHA-1 hex, or empty (no check).
pub enum Hasher {
    /// Bare SHA-256 hex digest.
    Sha256(Box<sha2::Sha256>),
    /// `sha1:`-prefixed SHA-1 hex digest.
    Sha1(Box<sha1::Sha1>),
    /// Empty digest string: no hashing performed.
    None,
}

impl Hasher {
    /// Selects the hash algorithm from `digest`'s prefix (`sha1:` for SHA-1, empty for none,
    /// otherwise SHA-256).
    #[must_use]
    pub fn for_digest(digest: &str) -> Self {
        use sha1::Digest as _;
        if digest.is_empty() {
            Self::None
        } else if digest.starts_with("sha1:") {
            Self::Sha1(Box::new(sha1::Sha1::new()))
        } else {
            Self::Sha256(Box::new(sha2::Sha256::new()))
        }
    }

    /// Feeds the next chunk of bytes into the hasher.
    pub fn update(&mut self, bytes: &[u8]) {
        use sha1::Digest as _;
        match self {
            Self::Sha256(hasher) => hasher.update(bytes),
            Self::Sha1(hasher) => hasher.update(bytes),
            Self::None => {}
        }
    }

    /// Finalizes the hash as lowercase hex, or an empty string for [`Hasher::None`].
    #[must_use]
    pub fn finish(self) -> String {
        use sha1::Digest as _;
        match self {
            Self::Sha256(hasher) => hex(&hasher.finalize()),
            Self::Sha1(hasher) => hex(&hasher.finalize()),
            Self::None => String::new(),
        }
    }
}

/// Strips any `sha1:` prefix from a pinned digest string.
#[must_use]
pub fn wanted(pinned: &str) -> &str {
    pinned.strip_prefix("sha1:").unwrap_or(pinned)
}

/// Whether `computed` hex matches `pinned` (case-insensitive, stripping any `sha1:` prefix).
#[must_use]
pub fn matches(computed: &str, pinned: &str) -> bool {
    computed.eq_ignore_ascii_case(wanted(pinned))
}

/// Formats a human-readable mismatch message with cause and action first, digests last.
///
/// `app_name` is the application's display name (e.g., `"the application"` or a product name).
/// `outcome` is the caller's closing sentence (e.g., `"Nothing was installed."`).
#[must_use]
pub fn mismatch(pinned: &str, got: &str, app_name: &str, outcome: &str) -> String {
    let want = wanted(pinned);
    format!(
        "the download is not the file this version expects: its publisher replaced it, or it \
         arrived damaged. Try again, then update {app_name}. {outcome} Expected {want}, got {got}."
    )
}

/// Encodes `bytes` as lowercase hexadecimal.
#[must_use]
pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Extracts `member` from the zip `archive` into `out`, verifying `digest` if non-empty.
pub fn extract_member(
    archive: &Path,
    member: &str,
    out: &Path,
    digest: &str,
    chunk: usize,
) -> Result<(), String> {
    extract_member_with(archive, member, out, digest, chunk, None, None, None)
}

/// Extracts `member` from `archive` into `out` with optional size bound, progress callback, and
/// cancellation flag.
#[allow(clippy::too_many_arguments)]
pub fn extract_member_with(
    archive: &Path,
    member: &str,
    out: &Path,
    digest: &str,
    chunk: usize,
    max_bytes: Option<u64>,
    mut on_progress: Option<&mut dyn FnMut(u64)>,
    cancel: Option<&AtomicBool>,
) -> Result<(), String> {
    let file = File::open(archive)
        .map_err(|error| format!("{} cannot be read: {error}", archive.display()))?;
    let mut zip = zip::ZipArchive::new(BufReader::new(file))
        .map_err(|error| format!("{} is not a zip: {error}", archive.display()))?;
    let entry = zip
        .by_name(member)
        .map_err(|error| format!("{member} is not in the archive: {error}"))?;

    let mut reader: Box<dyn Read> = match max_bytes {
        Some(limit) => Box::new(entry.take(limit.saturating_add(1))),
        None => Box::new(entry),
    };

    let written = File::create(out)
        .map_err(|error| format!("{} cannot be written: {error}", out.display()))?;
    let mut writer = BufWriter::new(written);
    let mut hasher = Hasher::for_digest(digest);
    let mut buffer = vec![0u8; chunk.max(1024)];
    let mut done: u64 = 0;

    loop {
        if cancel.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
            drop(writer);
            let _ = std::fs::remove_file(out);
            return Err("cancelled".to_owned());
        }
        let read = match reader.read(&mut buffer) {
            Ok(0) => break,
            Ok(n) => n,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => {
                drop(writer);
                let _ = std::fs::remove_file(out);
                return Err(format!("could not read {member}: {error}"));
            }
        };
        done += read as u64;
        if let Some(limit) = max_bytes
            && done > limit
        {
            drop(writer);
            let _ = std::fs::remove_file(out);
            return Err(format!(
                "{member} is larger than the expected {limit} bytes"
            ));
        }
        hasher.update(&buffer[..read]);
        writer
            .write_all(&buffer[..read])
            .map_err(|error| format!("could not write {}: {error}", out.display()))?;
        if let Some(ref mut cb) = on_progress {
            cb(done);
        }
    }
    writer
        .flush()
        .map_err(|error| format!("could not write {}: {error}", out.display()))?;
    drop(writer);

    if let Some(limit) = max_bytes
        && done != limit
    {
        let _ = std::fs::remove_file(out);
        return Err(format!("{member} was {done} bytes, expected {limit} bytes"));
    }
    if !digest.is_empty() {
        let got = hasher.finish();
        if !matches(&got, digest) {
            let _ = std::fs::remove_file(out);
            return Err(mismatch(
                digest,
                &got,
                "the application",
                "Nothing was installed.",
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("sm-bank-digest-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("scratch dir");
        dir
    }

    #[test]
    fn a_digest_is_read_as_the_kind_pinned() {
        let mut sha256 =
            Hasher::for_digest("e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
        sha256.update(b"");
        assert_eq!(
            sha256.finish(),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );

        let mut sha1 = Hasher::for_digest("sha1:da39a3ee5e6b4b0d3255bfef95601890afd80709");
        sha1.update(b"");
        assert_eq!(sha1.finish(), "da39a3ee5e6b4b0d3255bfef95601890afd80709");

        let mut none = Hasher::for_digest("");
        none.update(b"anything");
        assert_eq!(none.finish(), "");
    }

    #[test]
    fn the_sha1_prefix_comes_off_before_a_comparison() {
        assert!(matches("abc", "sha1:abc"));
        assert!(matches("abc", "abc"));
        assert!(!matches("abc", "sha1:abd"));
        assert_eq!(wanted("sha1:abc"), "abc");
        assert_eq!(wanted("abc"), "abc");
    }

    #[test]
    fn hex_case_does_not_decide_whether_a_download_was_correct() {
        assert!(matches("ABCDEF", "abcdef"));
        assert!(matches("abcdef", "sha1:ABCDEF"));
    }

    #[test]
    fn a_failed_pin_says_what_to_do_before_it_prints_a_digest() {
        let sentence = mismatch("sha1:abc123", "def456", "MyApp", "Nothing was installed.");
        let action = sentence.find("update MyApp").expect("the action");
        let outcome = sentence
            .find("Nothing was installed.")
            .expect("the outcome");
        let want = sentence.find("abc123").expect("the pinned digest");
        assert!(action < want, "{sentence}");
        assert!(outcome < want, "{sentence}");
        assert!(sentence.ends_with("got def456."), "{sentence}");
        assert!(!sentence.contains("sha1:"), "{sentence}");
    }

    #[test]
    fn a_part_file_is_hidden_and_named_after_the_bank() {
        let part = part_name("Roland SC-55 v3.7.sf2");
        assert_eq!(part.to_str(), Some(".Roland SC-55 v3.7.sf2.part"));
        assert!(!part.to_string_lossy().ends_with(".sf2"));
    }

    #[test]
    fn a_wildly_bigger_body_is_refused_but_a_close_one_is_not() {
        assert!(size_is_plausible(1_000, 1_000));
        assert!(size_is_plausible(1_999, 1_000));
        assert!(!size_is_plausible(2_001, 1_000));
        assert!(size_is_plausible(u64::MAX, 0));
    }

    #[test]
    fn a_member_is_extracted_and_checked() {
        let dir = scratch("extract");
        let archive = dir.join("a.zip");
        {
            let mut zip = zip::ZipWriter::new(File::create(&archive).expect("zip"));
            zip.start_file("bank.sf2", zip::write::SimpleFileOptions::default())
                .expect("member");
            zip.write_all(b"").expect("bytes");
            zip.finish().expect("finish");
        }
        let out = dir.join("out");
        let empty = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";
        assert_eq!(
            extract_member(&archive, "bank.sf2", &out, empty, CHUNK),
            Ok(())
        );
        let wrong = extract_member(&archive, "bank.sf2", &out, &"0".repeat(64), CHUNK);
        assert!(wrong.is_err_and(|why| why.contains("not the file")));
        assert!(extract_member(&archive, "other.sf2", &out, empty, CHUNK).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_unfinished_download_is_swept_and_real_banks_are_not() {
        let dir = scratch("sweep");
        let leftover = dir.join(".download.zip.part");
        let bank = dir.join("GeneralUser-GS.sf2");
        let notes = dir.join("notes.txt");
        for file in [&leftover, &bank, &notes] {
            std::fs::write(file, b"x").expect("file");
        }
        sweep_parts(&dir);
        assert!(!leftover.exists());
        assert!(bank.exists());
        assert!(notes.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
