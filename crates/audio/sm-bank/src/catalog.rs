//! The known General MIDI SoundFont catalog, compiled in from `data/soundfont-banks.conf`.

use std::sync::OnceLock;

/// The raw bank table, verbatim.
pub const TABLE: &str = include_str!("../data/soundfont-banks.conf");

/// How many banks are ranked in the shortlist (`1..=OFFERED`).
pub const OFFERED: u8 = 9;

/// How a bank can be obtained.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    /// Shipped with an application.
    Bundled,
    /// Direct download pinned by digest.
    Pinned,
    /// Published through a web page rather than a direct URL; carries [`CatalogBank::page`].
    Manual,
}

/// One row of the known-bank catalog.
#[derive(Debug, Clone, PartialEq)]
pub struct CatalogBank {
    /// Stable identifier, such as `colombogmgs2` or `sc55-v37`.
    pub id: &'static str,
    /// How this bank can be obtained.
    pub status: Status,
    /// Filename on disk once installed.
    pub name: &'static str,
    /// Direct download URL, for `Pinned` and `Bundled` rows.
    pub url: Option<&'static str>,
    /// Pinned digest (`<sha256 hex>` or `sha1:<sha1 hex>`).
    pub digest: Option<&'static str>,
    /// Exact byte size of the `.sf2` file.
    pub bytes: u64,
    /// Human-readable size string (e.g. `"261.8 MiB"`).
    pub size: &'static str,
    /// Archive filename when the bank is published inside a zip.
    pub archive: Option<&'static str>,
    /// Exact byte size of the archive, when known.
    pub archive_bytes: Option<u64>,
    /// Pinned digest of the archive, when known.
    pub archive_digest: Option<&'static str>,
    /// Member path inside the zip archive.
    pub member: Option<&'static str>,
    /// Download page URL for `Manual` rows.
    pub page: Option<&'static str>,
    /// Recommended volume multiplier for banks that clip at `1.0`.
    pub volume: Option<f32>,
    /// Song-to-song loudness spread in LU.
    pub spread: Option<f32>,
    /// Mean integrated loudness in LUFS at `music_volume: 1.0`.
    pub lufs: Option<f32>,
    /// License summary.
    pub license: &'static str,
    /// One-line summary note.
    pub note: &'static str,
    /// License filename accompanying the bank, if any.
    pub lic_name: Option<&'static str>,
    /// Direct URL for the accompanying license file, if any.
    pub lic_url: Option<&'static str>,
    /// Pinned digest for the accompanying license file, if any.
    pub lic_digest: Option<&'static str>,
    /// Shortlist rank (`1..=OFFERED`), if offered.
    pub rank: Option<u8>,
    /// Whether this is the recommended download bank.
    pub recommended: bool,
    /// Whether this is the default bundled bank.
    pub bundled: bool,
}

/// Every known bank in table order: the ranked shortlist first, then the rest by ascending spread.
pub fn catalog() -> &'static [CatalogBank] {
    static PARSED: OnceLock<Vec<CatalogBank>> = OnceLock::new();
    PARSED.get_or_init(|| parse(TABLE))
}

/// Looks up one bank by its catalog id.
#[must_use]
pub fn bank(id: &str) -> Option<&'static CatalogBank> {
    catalog().iter().find(|bank| bank.id == id)
}

/// The recommended bank, Colombo GM GS2 Vanilla 17.11.
#[must_use]
pub fn colombo() -> &'static CatalogBank {
    bank("colombogmgs2").expect("colombogmgs2 is in the compiled catalog")
}

/// Whether a catalog row can be downloaded automatically.
#[must_use]
pub fn fetchable(bank: &CatalogBank) -> bool {
    bank.status != Status::Manual && bank.url.is_some() && bank.digest.is_some()
}

fn parse(text: &'static str) -> Vec<CatalogBank> {
    let mut banks: Vec<CatalogBank> = Vec::new();
    for (number, line) in text.lines().enumerate() {
        let line = line.trim_end();
        let trimmed = line.trim_start();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if let Some(id) = trimmed.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            banks.push(CatalogBank {
                id,
                status: Status::Pinned,
                name: "",
                url: None,
                digest: None,
                bytes: 0,
                size: "",
                archive: None,
                archive_bytes: None,
                archive_digest: None,
                member: None,
                page: None,
                volume: None,
                spread: None,
                lufs: None,
                license: "",
                note: "",
                lic_name: None,
                lic_url: None,
                lic_digest: None,
                rank: None,
                recommended: false,
                bundled: false,
            });
            continue;
        }

        let bank = banks.last_mut().unwrap_or_else(|| {
            panic!("soundfont-banks.conf:{}: a key before any [id]", number + 1)
        });
        let (key, value) = trimmed.split_once(char::is_whitespace).unwrap_or_else(|| {
            panic!(
                "soundfont-banks.conf:{}: `{trimmed}` has no value",
                number + 1
            )
        });
        let value = value.trim_start();

        match key {
            "status" => {
                bank.status = match value {
                    "bundled" => Status::Bundled,
                    "pinned" => Status::Pinned,
                    "manual" => Status::Manual,
                    other => panic!(
                        "soundfont-banks.conf:{}: unknown status `{other}`",
                        number + 1
                    ),
                }
            }
            "name" => bank.name = value,
            "url" => bank.url = Some(value),
            "digest" => bank.digest = Some(value),
            "bytes" => {
                bank.bytes = value.parse().unwrap_or_else(|_| {
                    panic!(
                        "soundfont-banks.conf:{}: `{value}` is not a size",
                        number + 1
                    )
                })
            }
            "size" => bank.size = value,
            "archive" => bank.archive = Some(value),
            "archive_bytes" => {
                bank.archive_bytes = Some(value.parse().unwrap_or_else(|_| {
                    panic!(
                        "soundfont-banks.conf:{}: `{value}` is not an archive size",
                        number + 1
                    )
                }))
            }
            "archive_digest" => bank.archive_digest = Some(value),
            "member" => bank.member = Some(value),
            "page" => bank.page = Some(value),
            "volume" => {
                bank.volume = Some(value.parse().unwrap_or_else(|_| {
                    panic!(
                        "soundfont-banks.conf:{}: `{value}` is not a level",
                        number + 1
                    )
                }))
            }
            "spread" => {
                bank.spread = Some(value.parse().unwrap_or_else(|_| {
                    panic!(
                        "soundfont-banks.conf:{}: `{value}` is not a spread",
                        number + 1
                    )
                }))
            }
            "lufs" => {
                bank.lufs = Some(value.parse().unwrap_or_else(|_| {
                    panic!(
                        "soundfont-banks.conf:{}: `{value}` is not a loudness",
                        number + 1
                    )
                }))
            }
            "license" => bank.license = value,
            "note" => bank.note = value,
            "lic_name" => bank.lic_name = Some(value),
            "lic_url" => bank.lic_url = Some(value),
            "lic_digest" => bank.lic_digest = Some(value),
            "rank" => {
                let rank: u8 = value.parse().unwrap_or_else(|_| {
                    panic!(
                        "soundfont-banks.conf:{}: `{value}` is not a rank",
                        number + 1
                    )
                });
                if rank == 0 || rank > OFFERED {
                    panic!(
                        "soundfont-banks.conf:{}: rank {rank} is outside 1..={OFFERED}",
                        number + 1
                    );
                }
                bank.rank = Some(rank);
            }
            "recommended" => bank.recommended = value == "1",
            "bundled" => bank.bundled = value == "1",
            other => panic!("soundfont-banks.conf:{}: unknown key `{other}`", number + 1),
        }
    }
    banks
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nine_banks_are_ranked_and_they_come_first() {
        let ranked: Vec<(&str, u8)> = catalog()
            .iter()
            .filter_map(|bank| bank.rank.map(|rank| (bank.id, rank)))
            .collect();
        assert_eq!(ranked.len(), usize::from(OFFERED), "{ranked:?}");
        let seen: Vec<u8> = ranked.iter().map(|(_, rank)| *rank).collect();
        assert_eq!(seen, (1..=OFFERED).collect::<Vec<_>>(), "{ranked:?}");
        assert_eq!(ranked[0].0, "generaluser");
        let first_unranked = catalog()
            .iter()
            .position(|bank| bank.rank.is_none())
            .expect("some rows are unranked");
        assert_eq!(first_unranked, usize::from(OFFERED));
    }

    #[test]
    fn one_bank_is_recommended_and_points_to_songmachine_lib() {
        let picked: Vec<&str> = catalog()
            .iter()
            .filter(|bank| bank.recommended)
            .map(|bank| bank.id)
            .collect();
        assert_eq!(picked, ["colombogmgs2"]);
        let bank = colombo();
        assert!(fetchable(bank));
        assert_eq!(bank.archive_bytes, Some(237_967_501));
        assert!(
            bank.url
                .is_some_and(|u| u.starts_with("https://github.com/rrgmc/songmachine-lib/"))
        );
    }

    #[test]
    fn no_two_rows_name_the_same_file() {
        let mut names: Vec<&str> = catalog().iter().map(|bank| bank.name).collect();
        names.sort_unstable();
        let count = names.len();
        names.dedup();
        assert_eq!(names.len(), count);
    }

    #[test]
    fn anything_fetchable_is_pinned_by_a_digest() {
        for bank in catalog() {
            if bank.status == Status::Manual {
                assert!(!fetchable(bank), "{} must not be fetchable", bank.id);
                assert!(bank.url.is_none());
                assert!(bank.page.is_some());
                continue;
            }
            assert!(fetchable(bank), "{} should be fetchable", bank.id);
            let digest = bank.digest.expect("digest");
            let ok = match digest.strip_prefix("sha1:") {
                Some(sha1) => sha1.len() == 40 && sha1.chars().all(|c| c.is_ascii_hexdigit()),
                None => digest.len() == 64 && digest.chars().all(|c| c.is_ascii_hexdigit()),
            };
            assert!(ok, "{} has a malformed digest: {digest}", bank.id);
        }
    }

    #[test]
    fn an_unknown_name_is_none() {
        assert!(bank("nonesuch").is_none());
        assert!(bank("").is_none());
    }
}
