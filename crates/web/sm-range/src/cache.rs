//! The bounded disk cache: fixed-size blocks of remote files, evicted least recently used first.
//!
//! ```text
//! <dir>/blocks/<key>/<index>.blk   one block of one version of one file
//! <dir>/files/<url hash>           the length and ETag last seen for a URL
//! ```
//!
//! A key names one URL at one `ETag`, one length and one block size, so blocks of two versions of a
//! file are never mixed. Only blocks count against the limit; the per-URL records are a few bytes
//! each.

use std::collections::HashMap;
use std::fs;
use std::io::Write;
#[cfg(test)]
use std::path::Path;
use std::path::PathBuf;

use sha2::{Digest, Sha256};

const BLOCKS: &str = "blocks";
const FILES: &str = "files";
const BLOCK_EXT: &str = "blk";
const TEMP_EXT: &str = "tmp";

/// What the cache last learned about a URL from its server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Known {
    pub(crate) len: u64,
    pub(crate) etag: Option<String>,
}

#[derive(Debug)]
struct Held {
    size: u64,
    used: u64,
}

#[derive(Debug)]
pub(crate) struct Cache {
    dir: PathBuf,
    limit: u64,
    total: u64,
    tick: u64,
    blocks: HashMap<(String, u64), Held>,
}

impl Cache {
    /// Opens or creates a cache folder, taking stock of what an earlier run left in it.
    pub(crate) fn open(dir: PathBuf, limit: u64) -> std::io::Result<Self> {
        fs::create_dir_all(dir.join(BLOCKS))?;
        fs::create_dir_all(dir.join(FILES))?;
        let mut found = Vec::new();
        for key_dir in fs::read_dir(dir.join(BLOCKS))? {
            let key_dir = key_dir?;
            if !key_dir.file_type()?.is_dir() {
                continue;
            }
            let key = key_dir.file_name().to_string_lossy().into_owned();
            let mut any = false;
            for block in fs::read_dir(key_dir.path())? {
                let block = block?;
                let path = block.path();
                let index = path
                    .extension()
                    .filter(|ext| *ext == BLOCK_EXT)
                    .and_then(|_| path.file_stem()?.to_str()?.parse::<u64>().ok());
                let Some(index) = index else {
                    // A write an earlier run did not finish, or something that is not ours.
                    let _ = fs::remove_file(&path);
                    continue;
                };
                let meta = block.metadata()?;
                found.push((meta.modified().ok(), key.clone(), index, meta.len()));
                any = true;
            }
            if !any {
                let _ = fs::remove_dir(key_dir.path());
            }
        }
        // What was read longest ago goes first, as it would have in the run that wrote it.
        found.sort_by_key(|(modified, ..)| *modified);
        let mut cache = Self {
            dir,
            limit,
            total: 0,
            tick: 0,
            blocks: HashMap::new(),
        };
        for (_, key, index, size) in found {
            cache.tick += 1;
            cache.total += size;
            cache.blocks.insert(
                (key, index),
                Held {
                    size,
                    used: cache.tick,
                },
            );
        }
        cache.evict_to(cache.limit);
        Ok(cache)
    }

    pub(crate) fn total(&self) -> u64 {
        self.total
    }

    pub(crate) fn contains(&self, key: &str, index: u64) -> bool {
        self.blocks.contains_key(&(key.to_owned(), index))
    }

    /// A cached block, or `None` when it is not held or no longer reads as `size` bytes.
    pub(crate) fn get(&mut self, key: &str, index: u64, size: u64) -> Option<Vec<u8>> {
        let id = (key.to_owned(), index);
        self.blocks.get(&id)?;
        match fs::read(self.block_path(key, index)) {
            Ok(bytes) if bytes.len() as u64 == size => {
                self.tick += 1;
                if let Some(held) = self.blocks.get_mut(&id) {
                    held.used = self.tick;
                }
                Some(bytes)
            }
            _ => {
                self.remove(&id);
                None
            }
        }
    }

    /// Keeps a block, evicting the least recently used ones to make room. A block larger than the
    /// whole limit is not kept. A failure to write is not an error for the reader: it only means
    /// the block will be fetched again.
    pub(crate) fn put(&mut self, key: &str, index: u64, bytes: &[u8]) {
        let size = bytes.len() as u64;
        if size > self.limit {
            return;
        }
        let id = (key.to_owned(), index);
        self.remove(&id);
        self.evict_to(self.limit - size);
        let path = self.block_path(key, index);
        let temp = path.with_extension(TEMP_EXT);
        let written = path
            .parent()
            .map_or(Ok(()), fs::create_dir_all)
            .and_then(|()| {
                let mut file = fs::File::create(&temp)?;
                file.write_all(bytes)?;
                file.flush()
            })
            .and_then(|()| fs::rename(&temp, &path));
        if let Err(error) = written {
            tracing::debug!("could not keep a block in the cache: {error}");
            let _ = fs::remove_file(&temp);
            return;
        }
        self.tick += 1;
        self.total += size;
        self.blocks.insert(
            id,
            Held {
                size,
                used: self.tick,
            },
        );
    }

    /// Drops every block of a key.
    pub(crate) fn forget(&mut self, key: &str) {
        self.blocks.retain(|(held, _), entry| {
            if held == key {
                self.total -= entry.size;
                false
            } else {
                true
            }
        });
        let _ = fs::remove_dir_all(self.dir.join(BLOCKS).join(key));
    }

    pub(crate) fn known(&self, url: &str) -> Option<Known> {
        let text = fs::read_to_string(self.file_path(url)).ok()?;
        let mut lines = text.lines();
        if lines.next()? != url {
            return None;
        }
        let len = lines.next()?.parse().ok()?;
        let etag = lines
            .next()
            .filter(|tag| !tag.is_empty())
            .map(str::to_owned);
        Some(Known { len, etag })
    }

    pub(crate) fn remember(&self, url: &str, known: &Known) {
        let text = format!(
            "{url}\n{}\n{}\n",
            known.len,
            known.etag.as_deref().unwrap_or("")
        );
        let path = self.file_path(url);
        let temp = path.with_extension(TEMP_EXT);
        if fs::write(&temp, text)
            .and_then(|()| fs::rename(&temp, &path))
            .is_err()
        {
            let _ = fs::remove_file(&temp);
        }
    }

    fn evict_to(&mut self, room: u64) {
        while self.total > room {
            let Some(oldest) = self
                .blocks
                .iter()
                .min_by_key(|(_, held)| held.used)
                .map(|(id, _)| id.clone())
            else {
                break;
            };
            self.remove(&oldest);
        }
    }

    fn remove(&mut self, id: &(String, u64)) {
        if let Some(held) = self.blocks.remove(id) {
            self.total -= held.size;
            let path = self.block_path(&id.0, id.1);
            let _ = fs::remove_file(&path);
            if let Some(parent) = path.parent() {
                // Succeeds only once the folder is empty.
                let _ = fs::remove_dir(parent);
            }
        }
    }

    fn block_path(&self, key: &str, index: u64) -> PathBuf {
        self.dir
            .join(BLOCKS)
            .join(key)
            .join(format!("{index}.{BLOCK_EXT}"))
    }

    fn file_path(&self, url: &str) -> PathBuf {
        self.dir.join(FILES).join(hash(&[url]))
    }

    #[cfg(test)]
    pub(crate) fn dir(&self) -> &Path {
        &self.dir
    }
}

/// The key one version of one file's blocks are kept under.
pub(crate) fn key(url: &str, known: &Known, block_size: u64) -> String {
    hash(&[
        url,
        known.etag.as_deref().unwrap_or(""),
        &known.len.to_string(),
        &block_size.to_string(),
    ])
}

fn hash(parts: &[&str]) -> String {
    let mut digest = Sha256::new();
    for part in parts {
        digest.update(part.as_bytes());
        digest.update([0]);
    }
    digest.finalize()[..16]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "sm-range-cache-{name}-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn evicts_the_least_recently_used_block_to_stay_under_its_limit() {
        let dir = scratch("evict");
        let mut cache = Cache::open(dir.clone(), 30).expect("open");
        cache.put("k", 0, &[0; 10]);
        cache.put("k", 1, &[1; 10]);
        cache.put("k", 2, &[2; 10]);
        assert_eq!(cache.get("k", 0, 10), Some(vec![0; 10]));
        cache.put("k", 3, &[3; 10]);
        assert_eq!(cache.total(), 30);
        assert!(cache.contains("k", 0));
        assert!(
            !cache.contains("k", 1),
            "block 1 was the least recently used"
        );
        cache.put("k", 4, &[4; 40]);
        assert!(!cache.contains("k", 4), "larger than the whole limit");
        drop(cache);

        let reopened = Cache::open(dir.clone(), 20).expect("reopen");
        assert_eq!(reopened.total(), 20, "a smaller limit evicts on open");
        let _ = fs::remove_dir_all(reopened.dir());
    }

    #[test]
    fn remembers_what_it_learned_about_a_url() {
        let dir = scratch("known");
        let cache = Cache::open(dir.clone(), 0).expect("open");
        let known = Known {
            len: 42,
            etag: Some("\"2a-1\"".to_owned()),
        };
        cache.remember("http://127.0.0.1:1/f", &known);
        assert_eq!(cache.known("http://127.0.0.1:1/f"), Some(known));
        assert_eq!(cache.known("http://127.0.0.1:1/g"), None);
        let _ = fs::remove_dir_all(dir);
    }
}
