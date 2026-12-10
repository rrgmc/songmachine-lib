//! Unpacking APK bundled assets into app-private storage using a `MANIFEST` file.
//!
//! Android APK assets are not ordinary filesystem files, while downstream consumers (fonts,
//! SoundFonts, images) open paths. Assets are therefore unpacked once into an application-owned
//! directory, tracked by a `MANIFEST` file containing sorted `size<TAB>path` lines.
//!
//! [`unpack`] takes a caller-supplied opener closure (on Android, typically wrapping
//! `sdl3::iostream::IOStream::from_file(path, "rb")`) rather than depending on SDL directly, so
//! the entire unpacking flow compiles and is unit-tested on every platform.

use std::collections::HashSet;
use std::fs;
use std::io;
use std::path::Path;

/// The bundled list of assets, at the APK asset root and at the root of the unpacked directory.
pub const MANIFEST: &str = "MANIFEST";

/// One line of the manifest: an asset's size in bytes and its relative path under the asset root.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Entry<'a> {
    /// Expected size in bytes, verified after unpacking.
    pub size: u64,
    /// Relative path with forward slashes, guaranteed safe by [`is_safe_asset_path`].
    pub path: &'a str,
}

impl<'a> Entry<'a> {
    /// Parses `size<TAB>path`, trimming surrounding whitespace.
    ///
    /// Returns `None` for malformed lines or any path rejected by [`is_safe_asset_path`].
    #[must_use]
    pub fn parse(line: &'a str) -> Option<Self> {
        let (size, path) = line.split_once('\t')?;
        let size = size.trim().parse().ok()?;
        let path = path.trim();
        is_safe_asset_path(path).then_some(Self { size, path })
    }
}

/// Parses every valid line in `manifest` in order, skipping malformed or unsafe lines.
#[must_use]
pub fn entries(manifest: &str) -> Vec<Entry<'_>> {
    manifest.lines().filter_map(Entry::parse).collect()
}

/// Returns paths listed in `installed` that no longer appear in `wanted`.
///
/// Both manifests go through [`Entry::parse`], so malformed or escaping paths in either are
/// ignored rather than acted on. An asset that only changed size has not departed.
#[must_use]
pub fn departed<'a>(installed: &'a str, wanted: &str) -> Vec<&'a str> {
    let kept: HashSet<&str> = entries(wanted).into_iter().map(|e| e.path).collect();
    entries(installed)
        .into_iter()
        .map(|entry| entry.path)
        .filter(|path| !kept.contains(path))
        .collect()
}

/// Returns whether `path` stays strictly inside the asset directory (non-empty, relative, no `..`).
///
/// Checks leading `/` and `\` in addition to `Path::is_absolute`, because manifests are written on
/// a build host and read on a device where "absolute" rules can differ (for example `/data/…` is
/// not considered absolute by `Path::is_absolute` on Windows).
#[must_use]
pub fn is_safe_asset_path(path: &str) -> bool {
    !(path.is_empty()
        || path.starts_with('/')
        || path.starts_with('\\')
        || path.contains("..")
        || Path::new(path).is_absolute())
}

/// Unpacks bundled assets into `dir` using `open` to read each named asset from the APK.
///
/// - If `open(MANIFEST)` fails, assumes no assets were bundled and returns quietly.
/// - If `dir/MANIFEST` already matches the APK's manifest verbatim, skips unpacking.
/// - Copies each entry, verifying the exact byte count. If any entry fails, withholds writing
///   `dir/MANIFEST` so the next launch retries.
/// - Removes files listed in the previous `dir/MANIFEST` that left the new manifest, leaving
///   unrelated files untouched.
/// - Writes `dir/MANIFEST` last as the completion marker.
pub fn unpack<R, F>(dir: &Path, mut open: F)
where
    R: io::Read,
    F: FnMut(&str) -> io::Result<R>,
{
    let Some(wanted) = read_asset_to_string(MANIFEST, &mut open) else {
        // An APK built without asset staging (e.g. native-only iteration): nothing to do.
        tracing::debug!("no asset manifest in the APK; nothing bundled to unpack");
        return;
    };

    let installed = fs::read_to_string(dir.join(MANIFEST)).ok();
    if installed.as_deref() == Some(wanted.as_str()) {
        tracing::debug!("bundled assets are already unpacked and current");
        return;
    }

    let wanted_entries = entries(&wanted);
    if wanted_entries.is_empty() {
        tracing::warn!("the asset manifest is present but lists nothing usable");
        return;
    }

    tracing::info!(
        files = wanted_entries.len(),
        dir = %dir.display(),
        "unpacking bundled assets"
    );

    let mut bytes: u64 = 0;
    let mut failed = 0usize;
    for entry in &wanted_entries {
        match unpack_one(entry, dir, &mut open) {
            Ok(written) => bytes += written,
            Err(error) => {
                failed += 1;
                tracing::error!(path = entry.path, %error, "could not unpack a bundled asset");
            }
        }
    }

    if failed > 0 {
        // Withhold the manifest so the next launch retries rather than treating a half-unpacked
        // directory as finished.
        tracing::error!(
            failed,
            of = wanted_entries.len(),
            "some assets did not unpack; will retry on the next start"
        );
        return;
    }

    // App-private storage survives upgrades, so remove assets that left the manifest. Only paths
    // the previous manifest listed are removed, so user-placed files are left alone.
    if let Some(installed) = installed.as_deref() {
        for path in departed(installed, &wanted) {
            match fs::remove_file(dir.join(path)) {
                Ok(()) => tracing::info!(path, "removed an asset this build no longer carries"),
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => {
                    tracing::warn!(path, %error, "could not remove a departed asset");
                }
            }
        }
    }

    // Written last as the completion marker.
    if let Err(error) = fs::write(dir.join(MANIFEST), &wanted) {
        tracing::error!(%error, "unpacked the assets but could not record the manifest");
        return;
    }
    tracing::info!(
        files = wanted_entries.len(),
        bytes,
        "bundled assets are ready"
    );
}

fn unpack_one<R, F>(entry: &Entry<'_>, dir: &Path, open: &mut F) -> io::Result<u64>
where
    R: io::Read,
    F: FnMut(&str) -> io::Result<R>,
{
    let target = dir.join(entry.path);
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent)?;
    }

    let mut source = open(entry.path)?;
    let mut sink = fs::File::create(&target)?;
    let written = io::copy(&mut source, &mut sink)?;

    if written != entry.size {
        return Err(io::Error::other(format!(
            "expected {} bytes, unpacked {written}",
            entry.size
        )));
    }
    Ok(written)
}

fn read_asset_to_string<R, F>(name: &str, open: &mut F) -> Option<String>
where
    R: io::Read,
    F: FnMut(&str) -> io::Result<R>,
{
    let mut stream = open(name).ok()?;
    let mut text = String::new();
    stream.read_to_string(&mut text).ok()?;
    Some(text)
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};

    use super::*;

    fn scratch_dir(label: &str) -> PathBuf {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let id = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "sm-android-assets-{label}-{}-{id}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create scratch dir");
        dir
    }

    fn fake_apk<'a>(
        files: &'a HashMap<&'a str, &'a [u8]>,
    ) -> impl FnMut(&str) -> io::Result<io::Cursor<&'a [u8]>> {
        move |name: &str| {
            files
                .get(name)
                .map(|bytes| io::Cursor::new(*bytes))
                .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, name.to_owned()))
        }
    }

    #[test]
    fn a_manifest_line_is_a_size_and_a_path() {
        let entry = Entry::parse("757076\tfonts/DejaVuSans.ttf").expect("parses");
        assert_eq!(entry.size, 757_076);
        assert_eq!(entry.path, "fonts/DejaVuSans.ttf");
    }

    #[test]
    fn surrounding_whitespace_does_not_defeat_the_parse() {
        let entry = Entry::parse(" 42 \t fonts/DejaVuSans.ttf ").expect("parses");
        assert_eq!(entry.size, 42);
        assert_eq!(entry.path, "fonts/DejaVuSans.ttf");
    }

    #[test]
    fn malformed_lines_are_skipped_rather_than_guessed_at() {
        assert!(Entry::parse("").is_none());
        assert!(Entry::parse("no tab here").is_none());
        assert!(Entry::parse("notanumber\tfonts/x.ttf").is_none());
        assert!(Entry::parse("123\t").is_none(), "empty path");
    }

    #[test]
    fn a_path_escaping_the_asset_folder_is_refused() {
        assert!(Entry::parse("10\t../settings.json").is_none());
        assert!(Entry::parse("10\tfonts/../../settings.json").is_none());
        assert!(Entry::parse("10\t/data/data/other/files/x").is_none());
        assert!(Entry::parse("10\t\\windows\\x").is_none());
        if cfg!(windows) {
            assert!(!is_safe_asset_path("D:\\x"));
        }
        assert!(is_safe_asset_path("fonts/DejaVuSans-LICENSE.txt"));
    }

    #[test]
    fn an_asset_that_left_the_manifest_is_reported_as_departed() {
        let installed = "1\tfonts/Old.ttf\n2\tfonts/DejaVuSans.ttf\n";
        let wanted = "2\tfonts/DejaVuSans.ttf\n3\tfonts/New.ttf\n";
        assert_eq!(departed(installed, wanted), ["fonts/Old.ttf"]);
    }

    #[test]
    fn a_file_that_only_changed_size_has_not_departed() {
        assert!(departed("1\tfonts/DejaVuSans.ttf\n", "2\tfonts/DejaVuSans.ttf\n").is_empty());
    }

    #[test]
    fn nothing_departs_when_the_manifests_agree() {
        let manifest = "1\ta.txt\n2\tb/c.txt\n";
        assert!(departed(manifest, manifest).is_empty());
    }

    #[test]
    fn an_unparseable_installed_line_leaves_its_file_alone() {
        let installed = "10\t../settings.json\nnonsense\n10\tgone.txt\n";
        assert_eq!(departed(installed, ""), ["gone.txt"]);
    }

    #[test]
    fn unpack_copies_assets_skips_when_current_and_removes_departed() {
        let dir = scratch_dir("roundtrip");

        let v1_manifest = b"4\tfonts/a.ttf\n3\told.txt\n";
        let v1_files: HashMap<&str, &[u8]> = HashMap::from([
            (MANIFEST, v1_manifest.as_slice()),
            ("fonts/a.ttf", b"font".as_slice()),
            ("old.txt", b"old".as_slice()),
        ]);
        unpack(&dir, fake_apk(&v1_files));
        assert_eq!(fs::read(dir.join("fonts/a.ttf")).unwrap(), b"font");
        assert_eq!(fs::read(dir.join("old.txt")).unwrap(), b"old");
        assert_eq!(fs::read(dir.join(MANIFEST)).unwrap(), v1_manifest);

        // Place an untracked file and modify an unpacked file; same manifest must skip re-unpack.
        fs::write(dir.join("manual.txt"), b"keep").unwrap();
        fs::write(dir.join("fonts/a.ttf"), b"edited").unwrap();
        unpack(&dir, fake_apk(&v1_files));
        assert_eq!(fs::read(dir.join("fonts/a.ttf")).unwrap(), b"edited");

        // Upgrade to v2: old.txt departs, fonts/a.ttf changes size, manual.txt stays untouched.
        let v2_manifest = b"6\tfonts/a.ttf\n";
        let v2_files: HashMap<&str, &[u8]> = HashMap::from([
            (MANIFEST, v2_manifest.as_slice()),
            ("fonts/a.ttf", b"fontv2".as_slice()),
        ]);
        unpack(&dir, fake_apk(&v2_files));
        assert_eq!(fs::read(dir.join("fonts/a.ttf")).unwrap(), b"fontv2");
        assert!(!dir.join("old.txt").exists());
        assert_eq!(fs::read(dir.join("manual.txt")).unwrap(), b"keep");
        assert_eq!(fs::read(dir.join(MANIFEST)).unwrap(), v2_manifest);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn unpack_withholds_manifest_on_size_mismatch() {
        let dir = scratch_dir("mismatch");
        let bad_manifest = b"99\tfonts/a.ttf\n";
        let files: HashMap<&str, &[u8]> = HashMap::from([
            (MANIFEST, bad_manifest.as_slice()),
            ("fonts/a.ttf", b"short".as_slice()),
        ]);
        unpack(&dir, fake_apk(&files));
        assert!(
            !dir.join(MANIFEST).exists(),
            "manifest must not be written when an asset failed size verification"
        );
        let _ = fs::remove_dir_all(&dir);
    }
}
