//! Listing folders, for a folder picker drawn inside a web page.
//!
//! A browser cannot hand a web page a folder path. A file input gives file contents, not locations,
//! and that is a security property, not a gap. So the picking is done on the server side: the
//! server lists a directory, the page draws it, and a click asks for the next one. The tools that
//! use this are on loopback and already read and write files as whoever ran them, so listing
//! directories grants nothing they did not already have.

use std::path::{Path, PathBuf};

#[cfg(any(target_os = "macos", test))]
mod macos;

#[cfg(windows)]
#[path = "windows.rs"]
mod platform;
#[cfg(not(windows))]
#[path = "other.rs"]
mod platform;

/// One folder in the listing, or one file.
///
/// Paths are carried as `String`s because that is what a template can render and what a query
/// string can hold.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Folder {
    /// What to show.
    pub name: String,
    /// Where it goes.
    pub path: String,
}

/// A directory listing, plus the trail above it.
#[derive(Debug, Clone, Default)]
pub struct Listing {
    /// Where we are. `None` means the list of drives, which only Windows has.
    pub here: Option<String>,
    /// The folder above, if there is one.
    pub parent: Option<String>,
    /// Sub-folders, sorted by name: one page of them. See [`PAGE`].
    pub rows: Vec<Folder>,
    /// The files the caller asked for, sorted by name: what the page has left after its folders.
    ///
    /// Empty from [`list`], which asks for none.
    pub files: Vec<Folder>,
    /// Why the listing is short, when it is.
    pub error: Option<String>,
    /// What is being narrowed by, as it was typed.
    pub filter: String,
    /// How many entries match, of which [`Self::rows`] (and [`Self::files`]) is a page.
    pub total: usize,
    /// Where this page starts, counting from zero.
    pub offset: usize,
    /// The query string for the page before, empty when this is the first.
    pub previous: String,
    /// The query string for the page after, empty when this is the last.
    pub next: String,
}

/// What to list, and which part of it.
#[derive(Debug, Clone, Default)]
pub struct Ask {
    /// Which folder. `None` means the drives.
    pub here: Option<PathBuf>,
    /// Show only entries whose name holds this, ignoring case. Empty shows all of them.
    pub filter: String,
    /// Which page, as a row index from the start of what matched.
    pub offset: usize,
}

/// How many folders a page of the picker holds.
pub const PAGE: usize = 100;

/// Lists one page of what is under `ask.here`, or the drives when it is `None`.
///
/// A folder that cannot be read returns a listing with [`Listing::error`] populated rather than
/// failing, so the user can still navigate back out of it.
pub fn list(ask: &Ask) -> Listing {
    list_with(ask, PAGE, |_| false)
}

/// [`list`], with the files `wanted_file` accepts listed after the folders.
///
/// Folders and files form one sequence under one pager, folders first, so a page turn walks
/// through both and [`Listing::total`] covers both. The filter narrows a file by name as it
/// narrows a folder. The drive list holds no files.
pub fn list_with(ask: &Ask, page: usize, wanted_file: impl Fn(&Path) -> bool) -> Listing {
    list_matching(ask, page, wanted_file, |_, _| false)
}

/// [`list_with`], where the filter also keeps a file that `also_matches` accepts.
///
/// A file's name is tried first. `also_matches` sees the file and the filter in lower case, and it
/// runs only for a file whose name the filter turned away.
pub fn list_matching(
    ask: &Ask,
    page: usize,
    wanted_file: impl Fn(&Path) -> bool,
    also_matches: impl Fn(&Path, &str) -> bool,
) -> Listing {
    let page = page.max(1);
    let Some(here) = ask.here.as_deref() else {
        return platform::drives();
    };

    let mut listing = Listing {
        here: Some(here.display().to_string()),
        parent: here.parent().map(|parent| parent.display().to_string()),
        filter: ask.filter.clone(),
        ..Default::default()
    };

    let entries = match std::fs::read_dir(here) {
        Ok(entries) => entries,
        Err(error) => {
            listing.error = Some(format!("{} could not be read: {error}", here.display()));
            return listing;
        }
    };

    let wanted = ask.filter.to_lowercase();
    let mut found: Vec<(String, PathBuf)> = Vec::new();
    let mut files: Vec<(String, PathBuf)> = Vec::new();
    for entry in entries.flatten() {
        // `file_type` rather than `metadata`, so a symlink is reported as a symlink instead of
        // being followed into a cycle or a dead network mount.
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        let path = entry.path();
        if !kind.is_dir() && !(kind.is_file() && wanted_file(&path)) {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        if !worth_showing(&entry, &name) {
            continue;
        }
        if !wanted.is_empty()
            && !name.to_lowercase().contains(&wanted)
            && !(kind.is_file() && also_matches(&path, &wanted))
        {
            continue;
        }
        if kind.is_dir() {
            found.push((name, path));
        } else {
            files.push((name, path));
        }
    }

    found.sort_by_key(|(name, _)| name.to_lowercase());
    files.sort_by_key(|(name, _)| name.to_lowercase());
    let folders = found.len();

    listing.total = folders + files.len();
    let last_page = listing.total.saturating_sub(1) / page * page;
    listing.offset = ask.offset.min(last_page);
    if listing.offset > 0 {
        listing.previous = page_at(ask, listing.offset.saturating_sub(page));
    }
    if listing.offset + page < listing.total {
        listing.next = page_at(ask, listing.offset + page);
    }

    let row = |(name, path): (String, PathBuf)| Folder {
        name,
        path: path.display().to_string(),
    };
    listing.rows = found
        .into_iter()
        .skip(listing.offset)
        .take(page)
        .map(row)
        .collect();
    listing.files = files
        .into_iter()
        .skip(listing.offset.saturating_sub(folders))
        .take(page - listing.rows.len())
        .map(row)
        .collect();
    listing
}

/// The same folder and filter at another offset, as a query string with no leading `?`.
fn page_at(ask: &Ask, offset: usize) -> String {
    let encode =
        |value: &str| form_urlencoded::byte_serialize(value.as_bytes()).collect::<String>();
    let mut parts = Vec::new();
    if let Some(here) = ask.here.as_deref() {
        parts.push(format!("at={}", encode(&here.display().to_string())));
    }
    if !ask.filter.is_empty() {
        parts.push(format!("filter={}", encode(&ask.filter)));
    }
    if offset > 0 {
        parts.push(format!("offset={offset}"));
    }
    parts.join("&")
}

/// Whether a directory entry belongs in a folder picker (skips dot-prefixed and hidden/system
/// entries on Windows).
fn worth_showing(entry: &std::fs::DirEntry, name: &str) -> bool {
    if name.starts_with('.') {
        return false;
    }
    !platform::is_concealed(entry)
}

/// Where the picker should start when nothing else says: the user's home directory.
#[must_use]
pub fn start() -> Option<PathBuf> {
    directories::UserDirs::new().map(|dirs| dirs.home_dir().to_path_buf())
}

/// What a shortcut is called.
///
/// [`PlaceName::Home`] and [`PlaceName::ICloudDrive`] are localized by the caller; a storage
/// provider's folder carries the name its provider gave it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlaceName {
    /// The home folder.
    Home,
    /// iCloud Drive.
    ICloudDrive,
    /// A folder that has a name of its own.
    Named(String),
}

/// A folder a picker offers in one press, from any folder it is on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    /// What to show.
    pub name: PlaceName,
    /// Where it goes.
    pub path: String,
}

/// The shortcuts a picker draws beside its listing: home, and the cloud folders macOS keeps apart.
#[must_use]
pub fn places() -> Vec<Place> {
    let Some(home) = start() else {
        return Vec::new();
    };
    #[cfg_attr(not(target_os = "macos"), allow(unused_mut))]
    let mut places = vec![Place {
        name: PlaceName::Home,
        path: home.display().to_string(),
    }];
    #[cfg(target_os = "macos")]
    places.extend(macos::cloud_places(&home));
    places
}

#[cfg(test)]
mod tests {
    use super::*;

    use std::path::Path;
    use std::sync::atomic::{AtomicUsize, Ordering};

    static COUNTER: AtomicUsize = AtomicUsize::new(0);

    struct Scratch(PathBuf);

    impl Scratch {
        fn new(label: &str) -> Self {
            let id = COUNTER.fetch_add(1, Ordering::Relaxed);
            let dir = std::env::temp_dir()
                .join(format!("sm-folders-{label}-{}-{id}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).expect("creating scratch dir");
            Self(dir)
        }

        fn path(&self) -> &Path {
            &self.0
        }

        fn join(&self, name: &str) -> PathBuf {
            self.0.join(name)
        }

        fn to_path_buf(&self) -> PathBuf {
            self.0.clone()
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn all_of(here: &Path) -> Listing {
        list(&Ask {
            here: Some(here.to_path_buf()),
            ..Ask::default()
        })
    }

    fn folders(name: &str, count: usize) -> Scratch {
        let scratch = Scratch::new(name);
        for number in 0..count {
            std::fs::create_dir_all(scratch.join(&format!("folder-{number:04}")))
                .expect("making a test folder");
        }
        scratch
    }

    #[test]
    fn a_macos_home_offers_icloud_drive_and_each_storage_provider() {
        let scratch = Scratch::new("places-cloud");
        let home = scratch.join("home");
        let library = home.join("Library");
        let icloud = library.join("Mobile Documents").join("com~apple~CloudDocs");
        let storage = library.join("CloudStorage");
        for folder in [
            icloud.clone(),
            storage.join("OneDrive-Personal"),
            storage.join("Dropbox"),
            storage.join(".hidden"),
        ] {
            std::fs::create_dir_all(folder).expect("making a test folder");
        }
        std::fs::write(storage.join("a-file"), b"").expect("writing a test file");

        let place = |name: PlaceName, path: PathBuf| Place {
            name,
            path: path.display().to_string(),
        };
        assert_eq!(
            macos::cloud_places(&home),
            vec![
                place(PlaceName::ICloudDrive, icloud),
                place(
                    PlaceName::Named("Dropbox".to_owned()),
                    storage.join("Dropbox"),
                ),
                place(
                    PlaceName::Named("OneDrive-Personal".to_owned()),
                    storage.join("OneDrive-Personal"),
                ),
            ]
        );
    }

    #[test]
    fn a_home_with_no_cloud_folder_offers_none() {
        let scratch = Scratch::new("places-none");
        assert!(macos::cloud_places(&scratch.join("home")).is_empty());
    }

    #[test]
    fn a_folder_that_cannot_be_read_reports_why_instead_of_failing() {
        let listing = all_of(Path::new("/definitely/not/a/real/folder/anywhere"));
        assert!(listing.error.is_some(), "the reason should be carried");
        assert!(listing.rows.is_empty());
        assert!(listing.here.is_some());
    }

    #[test]
    fn listing_sorts_case_insensitively_and_skips_dotted_names() {
        let scratch = Scratch::new("folders-sorted");
        for name in ["beta", "Alpha", ".hidden"] {
            std::fs::create_dir_all(scratch.join(name)).expect("making a test folder");
        }
        std::fs::write(scratch.join("a-file.mid"), b"").expect("writing a test file");

        let listing = all_of(scratch.path());
        let names: Vec<&str> = listing.rows.iter().map(|r| r.name.as_str()).collect();
        assert_eq!(names, ["Alpha", "beta"]);
    }

    #[test]
    fn a_big_folder_draws_a_page_and_counts_the_rest() {
        let scratch = folders("folders-paged", PAGE + 30);

        let first = all_of(scratch.path());
        assert_eq!(first.rows.len(), PAGE);
        assert_eq!(first.total, PAGE + 30);
        assert_eq!(first.rows[0].name, "folder-0000");
        assert!(first.previous.is_empty());
        assert!(!first.next.is_empty());

        let second = list(&Ask {
            here: Some(scratch.to_path_buf()),
            offset: PAGE,
            ..Ask::default()
        });
        assert_eq!(second.rows.len(), 30);
        assert_eq!(second.rows[0].name, format!("folder-{PAGE:04}"));
        assert!(!second.previous.is_empty());
        assert!(second.next.is_empty());
    }

    #[test]
    fn a_page_above_the_end_draws_the_last_one() {
        let scratch = folders("folders-past-the-end", PAGE + 5);

        let listing = list(&Ask {
            here: Some(scratch.to_path_buf()),
            offset: PAGE * 40,
            ..Ask::default()
        });
        assert_eq!(listing.offset, PAGE);
        assert_eq!(listing.rows.len(), 5);
    }

    #[test]
    fn the_filter_narrows_by_name_ignoring_case() {
        let scratch = Scratch::new("folders-filtered");
        for name in ["Brasil", "brasileiras", "Ingles", "Rock"] {
            std::fs::create_dir_all(scratch.join(name)).expect("making a test folder");
        }

        let listing = list(&Ask {
            here: Some(scratch.to_path_buf()),
            filter: "BRAS".to_owned(),
            ..Ask::default()
        });
        let names: Vec<&str> = listing.rows.iter().map(|r| r.name.as_str()).collect();
        assert_eq!(names, ["Brasil", "brasileiras"]);
        assert_eq!(listing.total, 2);
        assert_eq!(listing.filter, "BRAS");
    }

    #[test]
    fn asked_for_files_follow_the_folders() {
        let scratch = Scratch::new("folders-with-files");
        std::fs::create_dir_all(scratch.join("zebra")).expect("making a test folder");
        for name in ["b.mid", "A.kar", "notes.txt", ".hidden.mid"] {
            std::fs::write(scratch.join(name), b"").expect("writing a test file");
        }
        let songs = |path: &Path| path.extension().is_some_and(|e| e == "mid" || e == "kar");

        let listing = list_with(
            &Ask {
                here: Some(scratch.to_path_buf()),
                ..Ask::default()
            },
            PAGE,
            songs,
        );
        let folders: Vec<&str> = listing.rows.iter().map(|r| r.name.as_str()).collect();
        let files: Vec<&str> = listing.files.iter().map(|r| r.name.as_str()).collect();
        assert_eq!(folders, ["zebra"]);
        assert_eq!(files, ["A.kar", "b.mid"]);
        assert_eq!(listing.total, 3);

        let narrowed = list_with(
            &Ask {
                here: Some(scratch.to_path_buf()),
                filter: "B.M".to_owned(),
                ..Ask::default()
            },
            PAGE,
            songs,
        );
        assert!(narrowed.rows.is_empty());
        assert_eq!(narrowed.files.len(), 1);
    }

    #[test]
    fn a_page_turn_walks_from_folders_into_files() {
        let scratch = folders("folders-then-files", PAGE - 10);
        for number in 0..30 {
            std::fs::write(scratch.join(&format!("song-{number:04}.mid")), b"")
                .expect("writing a test file");
        }
        let ask = |offset| Ask {
            here: Some(scratch.to_path_buf()),
            offset,
            ..Ask::default()
        };

        let first = list_with(&ask(0), PAGE, |_| true);
        assert_eq!(first.rows.len(), PAGE - 10);
        assert_eq!(first.files.len(), 10);
        assert_eq!(first.total, PAGE + 20);
        assert!(!first.next.is_empty());

        let second = list_with(&ask(PAGE), PAGE, |_| true);
        assert!(second.rows.is_empty());
        assert_eq!(second.files.len(), 20);
        assert_eq!(second.files[0].name, "song-0010.mid");
    }

    #[test]
    fn a_page_turn_keeps_the_folder_and_the_filter() {
        let scratch = folders("folders-turn-keeps", PAGE + 1);

        let listing = list(&Ask {
            here: Some(scratch.to_path_buf()),
            filter: "folder".to_owned(),
            ..Ask::default()
        });
        assert!(listing.next.contains("at="), "{}", listing.next);
        assert!(listing.next.contains("filter=folder"), "{}", listing.next);
        assert!(
            listing.next.contains(&format!("offset={PAGE}")),
            "{}",
            listing.next
        );
    }

    #[cfg(windows)]
    #[test]
    fn a_hidden_or_system_folder_is_not_walked_to() {
        const NORMAL: u32 = 0x80;
        assert!(!platform::concealed(NORMAL));
        assert!(platform::concealed(NORMAL | 0x2), "hidden");
        assert!(platform::concealed(NORMAL | 0x4), "system");
    }
}
