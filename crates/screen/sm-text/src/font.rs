//! Font discovery, fallback chains for CJK and Thai, kerning control, and CJK script detection.

use std::path::{Path, PathBuf};

use sdl3::ttf::{Font, Sdl3TtfContext};

/// Why fonts could not be prepared.
#[derive(Debug, thiserror::Error)]
pub enum TextError {
    /// No usable font file was found.
    #[error("no font found; set the font path in settings (looked for: {0})")]
    NoFont(String),
    /// SDL could not load the font file.
    #[error("could not load font {path}: {message}")]
    Load {
        /// The file that failed.
        path: String,
        /// What SDL reported.
        message: String,
    },
}

/// The default cap on fallback font files attached behind a primary face.
///
/// Each entry opens another face per size from an 8–20 MB file; four covers Japanese, Korean,
/// Chinese and Thai on Windows (macOS takes three, Linux and Android two).
pub const MAX_FALLBACKS: usize = 4;

/// Which scripts a fallback font file draws, as a bitmask.
///
/// Simplified and Traditional Chinese are separate bits because a font routinely covers one and
/// not the other.
pub type Scripts = u8;

/// Kana and the kanji that go with them.
pub const JA: Scripts = 1 << 0;
/// Hangul.
pub const KO: Scripts = 1 << 1;
/// Simplified Chinese.
pub const SC: Scripts = 1 << 2;
/// Traditional Chinese.
pub const TC: Scripts = 1 << 3;
/// Thai.
pub const TH: Scripts = 1 << 4;
/// All four CJK scripts.
pub const CJK: Scripts = JA | KO | SC | TC;
/// Every script looked for in the fallback chain; the search ends once all are covered.
pub const ALL_SCRIPTS: Scripts = CJK | TH;

/// Fallback font files, each with the scripts it covers, in priority order.
///
/// A path without a leading `/` is resolved under `%WINDIR%\Fonts`.
///
/// Japanese leads so shared Han characters take Japanese forms; Korean is second; Chinese and
/// Thai follow. A file that is not present on disk is skipped.
const FALLBACK_CANDIDATES: &[(Scripts, &str)] = &[
    // Windows: `.ttc` collections, of which SDL3_ttf opens face 0 (regular weight).
    (JA, "msgothic.ttc"),
    (JA, "YuGothM.ttc"),
    (KO, "malgun.ttf"),
    (SC, "msyh.ttc"),
    // Thai before Traditional Chinese: with four slots one of five goes, and Microsoft YaHei
    // draws most traditional characters while Leelawadee UI is the only Thai face on Windows.
    (TH, "LeelawUI.ttf"),
    (TC, "msjh.ttc"),
    // macOS. The first literal is NFC and the file on disk NFD; APFS resolves either.
    (JA, "/System/Library/Fonts/ヒラギノ角ゴシック W3.ttc"),
    (CJK, "/System/Library/Fonts/Supplemental/Arial Unicode.ttf"),
    (JA | SC | TC, "/System/Library/Fonts/Hiragino Sans GB.ttc"),
    (JA | KO, "/System/Library/Fonts/AppleSDGothicNeo.ttc"),
    (TH, "/System/Library/Fonts/Thonburi.ttc"),
    (TH, "/System/Library/Fonts/Supplemental/Ayuthaya.ttf"),
    // Linux: Debian, Arch, Fedora. Same file in three folders, all four CJK scripts in face 0.
    (
        CJK,
        "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
    ),
    (CJK, "/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc"),
    (
        CJK,
        "/usr/share/fonts/google-noto-sans-cjk-fonts/NotoSansCJK-Regular.ttc",
    ),
    // Thai on Linux: Noto Sans Thai (Debian, Arch, Fedora) and Debian's TLWG Loma.
    (
        TH,
        "/usr/share/fonts/truetype/noto/NotoSansThai-Regular.ttf",
    ),
    (TH, "/usr/share/fonts/noto/NotoSansThai-Regular.ttf"),
    (
        TH,
        "/usr/share/fonts/google-noto-sans-thai-fonts/NotoSansThai-Regular.ttf",
    ),
    (TH, "/usr/share/fonts/google-noto/NotoSansThai-Regular.ttf"),
    (TH, "/usr/share/fonts/truetype/tlwg/Loma.ttf"),
    // Android (including Android TV): Noto Sans/Serif CJK, Noto Sans/Serif Thai, and legacy
    // DroidSansFallback.
    (CJK, "/system/fonts/NotoSansCJK-Regular.ttc"),
    (CJK, "/system/fonts/NotoSerifCJK-Regular.ttc"),
    (TH, "/system/fonts/NotoSansThai-Regular.ttf"),
    (TH, "/system/fonts/NotoSansThaiUI-Regular.ttf"),
    (TH, "/system/fonts/NotoSerifThai-Regular.ttf"),
    (SC | TC, "/system/fonts/DroidSansFallback.ttf"),
];

/// Primary system font candidates for the current platform, tried after `configured` and `bundled`.
pub(crate) fn primary_candidates(
    configured: Option<&Path>,
    bundled: Option<&Path>,
) -> Vec<PathBuf> {
    let mut paths = Vec::new();
    if let Some(path) = configured {
        paths.push(path.to_path_buf());
    }
    if let Some(path) = bundled {
        paths.push(path.to_path_buf());
    }
    if cfg!(windows) {
        let windows =
            std::env::var_os("WINDIR").map_or_else(|| PathBuf::from("C:\\Windows"), PathBuf::from);
        for name in ["segoeui.ttf", "arial.ttf", "tahoma.ttf", "calibri.ttf"] {
            paths.push(windows.join("Fonts").join(name));
        }
    } else if cfg!(target_os = "ios") {
        if let Some(root) = crate::platform::bundled_root() {
            paths.push(root.join("assets").join("fonts").join("DejaVuSans.ttf"));
        }
    } else if cfg!(target_os = "android") {
        if let Some(root) = crate::platform::bundled_root() {
            paths.push(root.join("assets").join("fonts").join("DejaVuSans.ttf"));
        }
        for path in [
            "/system/fonts/Roboto-Regular.ttf",
            "/system/fonts/NotoSans-Regular.ttf",
            "/system/fonts/DroidSans.ttf",
        ] {
            paths.push(PathBuf::from(path));
        }
    } else if cfg!(target_os = "macos") {
        for path in [
            "/System/Library/Fonts/Helvetica.ttc",
            "/System/Library/Fonts/Supplemental/Arial.ttf",
            "/Library/Fonts/Arial.ttf",
            "/Library/Fonts/Arial Unicode.ttf",
        ] {
            paths.push(PathBuf::from(path));
        }
    } else {
        for path in [
            "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
            "/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf",
            "/usr/share/fonts/TTF/DejaVuSans.ttf",
            "/usr/share/fonts/dejavu/DejaVuSans.ttf",
            "/usr/share/fonts/dejavu-sans-fonts/DejaVuSans.ttf",
            "/usr/share/fonts/truetype/noto/NotoSans-Regular.ttf",
            "/usr/share/fonts/noto/NotoSans-Regular.ttf",
        ] {
            paths.push(PathBuf::from(path));
        }
    }
    paths
}

/// Finds a usable primary font file.
///
/// A `configured` path wins when it exists, followed by `bundled`, then the platform's standard
/// sans-serif candidates.
#[must_use]
pub fn find_font(configured: Option<&Path>, bundled: Option<&Path>) -> Option<PathBuf> {
    primary_candidates(configured, bundled)
        .into_iter()
        .find(|path| path.is_file())
}

/// A human-readable list of the primary font paths searched on this platform, for error messages.
#[must_use]
pub fn font_candidates_summary() -> String {
    primary_candidates(None, None)
        .into_iter()
        .map(|p| p.display().to_string())
        .collect::<Vec<_>>()
        .join(", ")
}

/// Finds up to `max` fallback font files for CJK and Thai scripts.
///
/// When `configured` names an existing file, it is returned alone so the caller's choice is not
/// diluted with extra faces.
#[must_use]
pub fn find_fallback_fonts(configured: Option<&Path>, max: usize) -> Vec<PathBuf> {
    if let Some(path) = configured
        && path.is_file()
    {
        return vec![path.to_path_buf()];
    }
    let windows =
        std::env::var_os("WINDIR").map_or_else(|| PathBuf::from("C:\\Windows"), PathBuf::from);
    let resolve = |entry: &str| {
        if entry.starts_with('/') {
            PathBuf::from(entry)
        } else {
            windows.join("Fonts").join(entry)
        }
    };
    let candidates: Vec<(Scripts, &str)> = FALLBACK_CANDIDATES
        .iter()
        .filter(|(_, entry)| cfg!(windows) != entry.starts_with('/'))
        .copied()
        .collect();
    pick_fallbacks(&candidates, max, |entry| resolve(entry).is_file())
        .into_iter()
        .map(resolve)
        .collect()
}

/// Chooses up to `max` entries from `candidates` that are `present`, each covering at least one
/// script not yet covered by an earlier choice.
pub(crate) fn pick_fallbacks<'a>(
    candidates: &[(Scripts, &'a str)],
    max: usize,
    present: impl Fn(&str) -> bool,
) -> Vec<&'a str> {
    let mut chosen = Vec::new();
    let mut covered: Scripts = 0;
    for &(scripts, path) in candidates {
        if chosen.len() == max || covered == ALL_SCRIPTS {
            break;
        }
        if scripts & !covered == 0 || !present(path) {
            continue;
        }
        covered |= scripts;
        chosen.push(path);
    }
    chosen
}

/// Turns kerning off on `face`.
///
/// SDL3_ttf without HarfBuzz kerns incorrectly: it shifts the second glyph of a kerned pair but
/// leaves the pen unadjusted, opening a visible gap before the following glyph. Disabling kerning
/// makes each glyph use its own advance so measurement and drawing agree.
pub fn disable_kerning(face: &mut Font<'static>) {
    face.set_kerning(false);
}

/// Opens a font file at `px` pixels high with kerning disabled.
pub fn open_font(ttf: &Sdl3TtfContext, path: &Path, px: f32) -> Result<Font<'static>, TextError> {
    let mut face = ttf.load_font(path, px).map_err(|e| TextError::Load {
        path: path.display().to_string(),
        message: e.to_string(),
    })?;
    disable_kerning(&mut face);
    Ok(face)
}

/// Opens each fallback font in `files` at `px` pixels high (with kerning off) and attaches it
/// behind `face`.
///
/// Returns the opened fallback faces, which the caller must keep alive for as long as `face` is
/// used: SDL3_ttf detaches a fallback face as soon as it is closed.
///
/// Call this before `face` renders any text so SDL3_ttf does not cache `.notdef` glyphs first.
pub fn attach_fallbacks(
    ttf: &Sdl3TtfContext,
    face: &mut Font<'static>,
    files: &[PathBuf],
    px: f32,
) -> Vec<Font<'static>> {
    let mut opened = Vec::new();
    for path in files {
        let mut fallback = match ttf.load_font(path, px) {
            Ok(fallback) => fallback,
            Err(e) => {
                tracing::warn!(font = %path.display(), "fallback font refused: {e}");
                continue;
            }
        };
        disable_kerning(&mut fallback);
        match face.add_fallback_font(&fallback) {
            Ok(()) => opened.push(fallback),
            Err(e) => tracing::warn!(font = %path.display(), "fallback font not attached: {e}"),
        }
    }
    opened
}

/// Whether a character needs a CJK fallback face to draw.
///
/// Matches the main CJK, Kana, and Hangul blocks without triggering on Latin Extended characters
/// that primary sans-serif fonts already cover.
#[must_use]
pub fn is_cjk(character: char) -> bool {
    matches!(character as u32,
        0x1100..=0x11FF     // Hangul Jamo
        | 0x3000..=0x303F   // CJK symbols and punctuation, including ideographic space
        | 0x3040..=0x309F   // Hiragana
        | 0x30A0..=0x30FF   // Katakana
        | 0x3400..=0x4DBF   // CJK unified ideographs, extension A
        | 0x4E00..=0x9FFF   // CJK unified ideographs
        | 0xAC00..=0xD7AF   // Hangul syllables
        | 0xF900..=0xFAFF   // CJK compatibility ideographs
        | 0xFF00..=0xFFEF   // Halfwidth and fullwidth forms
    )
}

/// Whether any character in `text` needs a CJK fallback face.
#[must_use]
pub fn needs_cjk(text: &str) -> bool {
    text.chars().any(is_cjk)
}

#[cfg(test)]
mod tests {
    use super::*;

    const STOCK_WINDOWS: &[(Scripts, &str)] = &[
        (JA, "msgothic"),
        (JA, "yugoth"),
        (KO, "malgun"),
        (SC, "msyh"),
        (TH, "leelawui"),
        (TC, "msjh"),
    ];

    #[test]
    fn a_bundled_font_wins_over_system_ones() {
        let existing = Path::new("Cargo.toml");
        assert_eq!(
            find_font(None, Some(existing)).as_deref(),
            Some(existing),
            "an existing bundled font must be preferred to system fonts"
        );
    }

    #[test]
    fn an_absent_configured_or_bundled_font_is_skipped() {
        let absent = Path::new("definitely/not/a/font.ttf");
        assert_ne!(find_font(Some(absent), None).as_deref(), Some(absent));
        assert_ne!(find_font(None, Some(absent)).as_deref(), Some(absent));
    }

    #[test]
    fn a_configured_fallback_is_used_alone() {
        let existing = Path::new("Cargo.toml");
        assert_eq!(
            find_fallback_fonts(Some(existing), MAX_FALLBACKS),
            vec![existing.to_path_buf()]
        );
    }

    #[test]
    fn an_absent_configured_fallback_falls_back_to_list() {
        let absent = Path::new("definitely/not/a/font.ttc");
        let found = find_fallback_fonts(Some(absent), MAX_FALLBACKS);
        assert!(!found.iter().any(|p| p == absent));
        assert!(found.len() <= MAX_FALLBACKS);
    }

    #[test]
    fn windows_picks_japanese_korean_chinese_and_thai_without_duplicates() {
        let chosen = pick_fallbacks(STOCK_WINDOWS, MAX_FALLBACKS, |_| true);
        assert_eq!(chosen, ["msgothic", "malgun", "msyh", "leelawui"]);
    }

    #[test]
    fn missing_first_japanese_falls_through_to_second() {
        let chosen = pick_fallbacks(STOCK_WINDOWS, MAX_FALLBACKS, |p| p != "msgothic");
        assert_eq!(chosen, ["yugoth", "malgun", "msyh", "leelawui"]);
    }

    #[test]
    fn linux_noto_cjk_plus_thai_stops_once_all_scripts_are_covered() {
        let chosen = pick_fallbacks(FALLBACK_CANDIDATES, MAX_FALLBACKS, |p| {
            p.starts_with("/usr/share/fonts/")
        });
        assert_eq!(
            chosen,
            [
                "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
                "/usr/share/fonts/truetype/noto/NotoSansThai-Regular.ttf",
            ]
        );
    }

    #[test]
    fn android_picks_noto_cjk_and_thai() {
        let chosen = pick_fallbacks(FALLBACK_CANDIDATES, MAX_FALLBACKS, |p| {
            p.starts_with("/system/fonts/")
        });
        assert_eq!(
            chosen,
            [
                "/system/fonts/NotoSansCJK-Regular.ttc",
                "/system/fonts/NotoSansThai-Regular.ttf",
            ]
        );
    }

    #[test]
    fn cap_of_two_spends_slots_on_distinct_scripts() {
        let chosen = pick_fallbacks(STOCK_WINDOWS, 2, |_| true);
        assert_eq!(chosen, ["msgothic", "malgun"]);
    }

    #[test]
    fn empty_when_no_fallbacks_exist() {
        assert!(pick_fallbacks(FALLBACK_CANDIDATES, MAX_FALLBACKS, |_| false).is_empty());
    }

    #[test]
    fn cjk_detection_distinguishes_cjk_from_latin() {
        assert!(!needs_cjk("Hello, café, Łódź"));
        assert!(needs_cjk("桜"));
        assert!(needs_cjk("さくら"));
        assert!(needs_cjk("サクラ"));
        assert!(needs_cjk("한글"));
        assert!(needs_cjk("Title 中文"));
    }
}
