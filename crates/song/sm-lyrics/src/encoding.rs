//! File-level character encoding resolution for lyrics and plain text files.

use encoding_rs::{
    EUC_KR, Encoding, ISO_8859_2, ISO_8859_4, ISO_8859_13, SHIFT_JIS, UTF_8, WINDOWS_1250,
    WINDOWS_1252, WINDOWS_1254, WINDOWS_1257, WINDOWS_1258,
};
#[cfg(feature = "serde")]
use serde::{Deserialize, Serialize};
use std::borrow::Cow;

/// How the encoding for a file was arrived at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "snake_case"))]
pub enum EncodingSource {
    /// Explicitly declared by a caller or manifest (always wins when recognized).
    Declared,
    /// Input bytes are valid UTF-8 (including pure ASCII).
    Utf8,
    /// Statistically detected from the file's bytes.
    Detected,
    /// Fallback to Windows-1252.
    Fallback,
}

/// Whether `label` is a recognized WHATWG Encoding Standard label.
#[must_use]
pub fn is_known_label(label: &str) -> bool {
    Encoding::for_label(label.as_bytes()).is_some()
}

const CENTRAL: &[&Encoding] = &[WINDOWS_1250, ISO_8859_2];
const TURKISH: &[&Encoding] = &[WINDOWS_1254];
const BALTIC: &[&Encoding] = &[WINDOWS_1257, ISO_8859_13, ISO_8859_4];

const LATIN_DOMAINS: &[(&[u8], &[&Encoding])] = &[
    (b"pl", CENTRAL),
    (b"cz", CENTRAL),
    (b"sk", CENTRAL),
    (b"hu", CENTRAL),
    (b"hr", CENTRAL),
    (b"si", CENTRAL),
    (b"ba", CENTRAL),
    (b"ro", CENTRAL),
    (b"tr", TURKISH),
    (b"lt", BALTIC),
    (b"lv", BALTIC),
    (b"ee", BALTIC),
];

const LATIN_LANGUAGES: &[(&str, &[u8])] = &[
    ("pl", b"pl"),
    ("cs", b"cz"),
    ("sk", b"sk"),
    ("hu", b"hu"),
    ("hr", b"hr"),
    ("sl", b"si"),
    ("bs", b"ba"),
    ("ro", b"ro"),
    ("tr", b"tr"),
    ("lt", b"lt"),
    ("lv", b"lv"),
    ("et", b"ee"),
];

fn latin_domain(domain: &[u8]) -> Option<&'static [&'static Encoding]> {
    LATIN_DOMAINS
        .iter()
        .find(|(tld, _)| tld.eq_ignore_ascii_case(domain))
        .map(|&(_, encodings)| encodings)
}

/// Maps a BCP 47 language tag (e.g. `"pl"` or `"cs-CZ"`) to its TLD hint for `chardetng`, when
/// that language uses a non-Windows-1252 legacy Latin encoding.
#[must_use]
pub fn language_domain(language: &str) -> Option<&'static [u8]> {
    let primary = language.split(['-', '_']).next()?.trim();
    LATIN_LANGUAGES
        .iter()
        .find(|(subtag, _)| primary.eq_ignore_ascii_case(subtag))
        .map(|&(_, domain)| domain)
}

const WESTERN_LETTERS: &str = "áàâãäåæçéèêëíìîïñóòôõöøúùûüÿßœÁÀÂÃÄÅÆÇÉÈÊËÍÌÎÏÑÓÒÔÕÖØÚÙÛÜŒ";

const LATIN_LETTERS: &[(&Encoding, &str)] = &[
    (WINDOWS_1257, "ąčęėįšųūžĄČĘĖĮŠŲŪŽ"),
    (WINDOWS_1257, "āčēģīķļņšūžĀČĒĢĪĶĻŅŠŪŽ"),
    (WINDOWS_1257, "äöõüšžÄÖÕÜŠŽ"),
    (WINDOWS_1254, "çğıöşüâîûÇĞİÖŞÜÂÎÛ"),
    (WINDOWS_1250, "ąćęłńóśźżĄĆĘŁŃÓŚŹŻ"),
    (WINDOWS_1250, "áčďéěíňóřšťúůýžÁČĎÉĚÍŇÓŘŠŤÚŮÝŽ"),
    (WINDOWS_1250, "áäčďéíĺľňóôŕšťúýžÁÄČĎÉÍĹĽŇÓÔŔŠŤÚÝŽ"),
    (WINDOWS_1250, "áéíóöőúüűÁÉÍÓÖŐÚÜŰ"),
    (WINDOWS_1250, "čćđšžČĆĐŠŽ"),
    (WINDOWS_1250, "ăâîşţĂÂÎŞŢ"),
];

const NEUTRAL: &str = "’‘´`\u{AD}–—·";
const ORDINALS: &str = "ªº";
const BETWEEN_LETTERS: usize = 2;
const FAMILY_ERRORS: usize = 20;
const FAMILY_MARGIN: usize = 4;
const FAMILY_MARGIN_SHARE: usize = 10;
/// One broken byte in this many decoded characters still reads as EUC-KR or Shift-JIS.
const MULTI_BYTE_TOLERANCE: usize = 50;
const MIN_SCRIPT_LETTERS: usize = 8;

#[derive(Debug, Clone, Copy)]
struct Reading {
    letters: usize,
    errors: usize,
}

fn reading(encoding: &'static Encoding, bytes: &[u8], letters: &str) -> Reading {
    let (text, _, _) = encoding.decode(bytes);
    let chars: Vec<char> = text.chars().collect();
    let is_letter = |c: char| c.is_alphabetic() && !ORDINALS.contains(c);
    let mut read = Reading {
        letters: 0,
        errors: 0,
    };
    for (i, &ch) in chars.iter().enumerate() {
        let before = i.checked_sub(1).map(|j| chars[j]);
        let after = chars.get(i + 1).copied();
        if ch.is_ascii() || before == Some(ch) || after == Some(ch) {
            continue;
        }
        if is_letter(ch) {
            let lower_before = before.is_some_and(|c| is_letter(c) && c.is_lowercase());
            let upper_after = after.is_some_and(|c| is_letter(c) && c.is_uppercase());
            let misplaced =
                (ch.is_uppercase() && lower_before) || (ch.is_lowercase() && upper_after);
            if letters.contains(ch) && !misplaced {
                read.letters += 1;
            } else {
                read.errors += 1;
            }
        } else if !NEUTRAL.contains(ch)
            && before.is_some_and(is_letter)
            && after.is_some_and(is_letter)
        {
            read.errors += BETWEEN_LETTERS;
        }
    }
    read
}

fn latin_family(guess: &'static Encoding, bytes: &[u8]) -> Option<&'static Encoding> {
    let western = reading(WINDOWS_1252, bytes, WESTERN_LETTERS);
    if western.errors == 0 {
        return None;
    }
    let iso = |family: &Encoding| {
        let central = guess == ISO_8859_2 && family == WINDOWS_1250;
        let baltic = (guess == ISO_8859_13 || guess == ISO_8859_4) && family == WINDOWS_1257;
        (central || baltic).then_some(guess)
    };
    let (encoding, best) = LATIN_LETTERS
        .iter()
        .flat_map(|&(family, letters)| {
            std::iter::once(family)
                .chain(iso(family))
                .map(move |encoding| (encoding, reading(encoding, bytes, letters)))
        })
        .min_by_key(|(_, read)| (read.errors, usize::MAX - read.letters))?;
    let taken = best.letters >= MIN_SCRIPT_LETTERS
        && best.errors * FAMILY_ERRORS <= best.letters
        && western.errors >= best.errors + FAMILY_MARGIN.max(best.letters / FAMILY_MARGIN_SHARE);
    taken.then_some(encoding)
}

fn reads_as_another_script(guess: &'static Encoding, bytes: &[u8]) -> bool {
    if guess == WINDOWS_1252 {
        return false;
    }
    if guess == WINDOWS_1258 {
        return reads_as_vietnamese(bytes);
    }
    let multi_byte = !guess.is_single_byte();
    let japanese = guess == SHIFT_JIS;
    let decoded = if japanese {
        mostly_shift_jis(bytes)
    } else if multi_byte {
        guess.decode_without_bom_handling_and_without_replacement(bytes)
    } else {
        Some(guess.decode(bytes).0)
    };
    let Some(text) = decoded else {
        return false;
    };
    let (mut letters, mut latin, mut other, mut cjk_marks) = (0_usize, 0_usize, 0_usize, 0_usize);
    let mut before: Option<char> = None;
    for ch in text.chars().filter(|c| !c.is_ascii()) {
        let repeated = !multi_byte && before == Some(ch);
        before = Some(ch);
        let neutral = japanese && (ch == char::REPLACEMENT_CHARACTER || shift_jis_symbol(ch));
        if repeated || neutral {
            continue;
        }
        if ch.is_alphabetic() {
            letters += 1;
            if u32::from(ch) < 0x370 || (0x1E00..0x1F00).contains(&u32::from(ch)) {
                latin += 1;
            }
        } else if multi_byte && is_cjk_mark(ch) {
            cjk_marks += 1;
        } else {
            other += 1;
        }
    }
    if multi_byte {
        let script = letters - latin + cjk_marks;
        return script > other && latin <= letters - latin;
    }
    letters - latin >= MIN_SCRIPT_LETTERS && letters > other && latin * 2 < letters
}

fn is_cjk_mark(ch: char) -> bool {
    matches!(u32::from(ch), 0x3000..=0x303F | 0xFF00..=0xFFEF)
}

fn reads_as_vietnamese(bytes: &[u8]) -> bool {
    let (text, _, _) = WINDOWS_1258.decode(bytes);
    let (mut marks, mut tones) = (0_usize, 0_usize);
    let mut before: Option<char> = None;
    for ch in text.chars() {
        if matches!(ch, 'đ' | 'Đ' | 'ơ' | 'Ơ' | 'ư' | 'Ư') {
            marks += 1;
        } else if matches!(
            ch,
            '\u{300}' | '\u{301}' | '\u{303}' | '\u{309}' | '\u{323}'
        ) && before.is_some_and(char::is_alphabetic)
        {
            marks += 1;
            tones += 1;
        }
        before = Some(ch);
    }
    marks >= MIN_SCRIPT_LETTERS && tones > 0
}

fn mostly_strict_euc_kr(bytes: &[u8]) -> bool {
    let (mut pairs, mut broken) = (0_usize, 0_usize);
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] < 0x80 {
            i += 1;
            continue;
        }
        match bytes.get(i + 1) {
            Some(&trail) if bytes[i] >= 0xA1 && trail >= 0xA1 => {
                pairs += 1;
                i += 2;
            }
            _ => {
                broken += 1;
                i += 1;
            }
        }
    }
    pairs > 0 && broken * MULTI_BYTE_TOLERANCE <= pairs
}

/// The Shift-JIS reading of `bytes`, unless more of it is broken than a stray byte in a hand-typed
/// title explains.
fn mostly_shift_jis(bytes: &[u8]) -> Option<Cow<'_, str>> {
    let (text, _) = SHIFT_JIS.decode_without_bom_handling(bytes);
    let (mut decoded, mut broken) = (0_usize, 0_usize);
    for ch in text.chars().filter(|c| !c.is_ascii()) {
        if ch == char::REPLACEMENT_CHARACTER {
            broken += 1;
        } else {
            decoded += 1;
        }
    }
    (decoded > 0 && broken * MULTI_BYTE_TOLERANCE <= decoded).then_some(text)
}

/// A symbol Shift-JIS writes behind lead byte 0x81 (punctuation, arrows, stars, signs), which
/// Japanese titles use freely and Latin text never produces: windows-1252 leaves 0x81 out.
fn shift_jis_symbol(ch: char) -> bool {
    let mut buf = [0; 4];
    let (bytes, _, unmappable) = SHIFT_JIS.encode(ch.encode_utf8(&mut buf));
    !unmappable && bytes.first() == Some(&0x81)
}

fn korean_or_japanese(bytes: &[u8]) -> Option<&'static Encoding> {
    let candidates: [(&'static Encoding, std::ops::RangeInclusive<u32>); 2] =
        [(EUC_KR, 0xAC00..=0xD7AF), (SHIFT_JIS, 0x3040..=0x30FF)];
    for (encoding, script) in candidates {
        let text = if encoding == EUC_KR {
            if !mostly_strict_euc_kr(bytes) {
                continue;
            }
            encoding.decode_without_bom_handling(bytes).0
        } else {
            let Some(text) = mostly_shift_jis(bytes) else {
                continue;
            };
            text
        };
        let japanese = encoding == SHIFT_JIS;
        let (mut letters, mut in_script, mut other) = (0_usize, 0_usize, 0_usize);
        let mut before: Option<char> = None;
        for ch in text.chars().filter(|c| !c.is_ascii()) {
            let repeated = before == Some(ch);
            before = Some(ch);
            let neutral = japanese && (ch == char::REPLACEMENT_CHARACTER || shift_jis_symbol(ch));
            if repeated || neutral {
                continue;
            }
            if ch.is_alphabetic() {
                letters += 1;
                in_script += usize::from(script.contains(&u32::from(ch)));
            } else {
                other += 1;
            }
        }
        if in_script >= MIN_SCRIPT_LETTERS && letters > other && in_script * 2 > letters {
            return Some(encoding);
        }
    }
    None
}

/// Decided character encoding applied uniformly to every text payload in a file.
#[derive(Debug, Clone, Copy)]
pub struct TextDecoder {
    encoding: &'static Encoding,
    source: EncodingSource,
}

impl TextDecoder {
    /// Resolves the encoding from `samples` and an optional declared WHATWG label.
    #[must_use]
    pub fn resolve(samples: &[&[u8]], declared: Option<&str>) -> Self {
        Self::resolve_for_domain(samples, declared, None)
    }

    /// Resolves the encoding using an optional BCP 47 `language` hint (e.g. `"pl"`, `"cs-CZ"`).
    #[must_use]
    pub fn resolve_for_language(
        samples: &[&[u8]],
        declared: Option<&str>,
        language: Option<&str>,
    ) -> Self {
        Self::resolve_for_domain(samples, declared, language.and_then(language_domain))
    }

    /// Resolves the encoding using an optional TLD `domain` hint (e.g. `b"pl"`, `b"cz"`).
    #[must_use]
    pub fn resolve_for_domain(
        samples: &[&[u8]],
        declared: Option<&str>,
        domain: Option<&[u8]>,
    ) -> Self {
        if let Some(label) = declared
            && let Some(encoding) = Encoding::for_label(label.as_bytes())
        {
            return Self {
                encoding,
                source: EncodingSource::Declared,
            };
        }

        let total: usize = samples.iter().map(|s| s.len()).sum();
        if total == 0 {
            return Self {
                encoding: UTF_8,
                source: EncodingSource::Utf8,
            };
        }

        let mut joined = Vec::with_capacity(total);
        for sample in samples {
            joined.extend_from_slice(sample);
        }

        if std::str::from_utf8(&joined).is_ok() {
            return Self {
                encoding: UTF_8,
                source: EncodingSource::Utf8,
            };
        }

        let mut detector = chardetng::EncodingDetector::new(chardetng::Iso2022JpDetection::Allow);
        detector.feed(&joined, true);
        let guess = detector.guess(domain, chardetng::Utf8Detection::Deny);
        let expected = domain
            .and_then(latin_domain)
            .is_some_and(|encodings| encodings.contains(&guess));
        let mut encoding = if expected || reads_as_another_script(guess, &joined) {
            guess
        } else if domain.is_none()
            && let Some(latin) = latin_family(guess, &samples.join(&b'\n'))
        {
            latin
        } else {
            WINDOWS_1252
        };
        if encoding.is_single_byte()
            && let Some(cjk) = korean_or_japanese(&joined)
        {
            encoding = cjk;
        }
        let source = if encoding == WINDOWS_1252 {
            EncodingSource::Fallback
        } else {
            EncodingSource::Detected
        };
        Self { encoding, source }
    }

    /// Returns a UTF-8 decoder (useful for tests and synthetic inputs).
    #[must_use]
    pub fn utf8() -> Self {
        Self {
            encoding: UTF_8,
            source: EncodingSource::Utf8,
        }
    }

    /// Canonical WHATWG name of the resolved encoding.
    #[must_use]
    pub fn name(&self) -> &'static str {
        self.encoding.name()
    }

    /// How the encoding was chosen.
    #[must_use]
    pub fn source(&self) -> EncodingSource {
        self.source
    }

    /// Decodes `bytes`, replacing malformed sequences with U+FFFD rather than failing.
    #[must_use]
    pub fn decode(&self, bytes: &[u8]) -> String {
        let (text, _, _) = self.encoding.decode(bytes);
        text.into_owned()
    }
}

/// Re-encodes UTF-16LE/UTF-16BE bytes (identified by BOM) into UTF-8.
#[must_use]
pub fn from_utf16(bytes: &[u8]) -> Option<Vec<u8>> {
    let encoding = match bytes {
        [0xFF, 0xFE, ..] => encoding_rs::UTF_16LE,
        [0xFE, 0xFF, ..] => encoding_rs::UTF_16BE,
        _ => return None,
    };
    let (text, _) = encoding.decode_with_bom_removal(bytes);
    Some(text.into_owned().into_bytes())
}

/// Decodes a whole text file (handling UTF-16/UTF-8 BOMs and normalizing line endings to `\n`).
#[must_use]
pub fn decode_text_file(bytes: &[u8]) -> String {
    let transcoded = from_utf16(bytes);
    let bytes = transcoded.as_deref().unwrap_or(bytes);
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    let text = TextDecoder::resolve(&[bytes], None).decode(bytes);
    text.replace("\r\n", "\n").replace('\r', "\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_text_files_across_boms_and_legacy_encodings() {
        let words = "Olá, coração\nsegunda linha\n";
        let mut utf8_bom = b"\xEF\xBB\xBF".to_vec();
        utf8_bom.extend_from_slice(words.as_bytes());
        let mut utf16: Vec<u8> = vec![0xFF, 0xFE];
        utf16.extend(words.encode_utf16().flat_map(u16::to_le_bytes));
        let (legacy, _, _) = WINDOWS_1252.encode(words);

        assert_eq!(decode_text_file(words.as_bytes()), words);
        assert_eq!(decode_text_file(&utf8_bom), words);
        assert_eq!(decode_text_file(&utf16), words);
        assert_eq!(decode_text_file(&legacy), words);
    }

    #[test]
    fn declared_label_wins_and_language_hint_guides_latin_detection() {
        let (pl_bytes, _, _) = WINDOWS_1250.encode("Żółć gęślą jaźń");
        let dec = TextDecoder::resolve_for_language(&[&pl_bytes], None, Some("pl-PL"));
        assert_eq!(dec.name(), "windows-1250");
        assert_eq!(dec.source(), EncodingSource::Detected);
        assert_eq!(dec.decode(&pl_bytes), "Żółć gęślą jaźń");

        let declared = TextDecoder::resolve(&[b"hello"], Some("Shift_JIS"));
        assert_eq!(declared.name(), "Shift_JIS");
        assert_eq!(declared.source(), EncodingSource::Declared);
        assert!(is_known_label("windows-1252"));
        assert!(!is_known_label("cp-1252"));
    }

    fn shift_jis(lines: &[&str]) -> Vec<Vec<u8>> {
        lines
            .iter()
            .map(|line| SHIFT_JIS.encode(line).0.into_owned())
            .collect()
    }

    #[test]
    fn shift_jis_with_more_arrows_than_kana_stays_shift_jis() {
        let lines = [
            "夢の続き",
            "↓VIB ↓VIB ↓VIB",
            "↑VIB ↑VIB ↑VIB",
            "→ベース ←ドラム",
            "↓VIB ↑VIB ↓VIB ↑VIB",
            "★☆★☆",
        ];
        let samples = shift_jis(&lines);
        let refs: Vec<&[u8]> = samples.iter().map(Vec::as_slice).collect();
        let dec = TextDecoder::resolve(&refs, None);
        assert_eq!(dec.name(), "Shift_JIS");
        assert_eq!(dec.decode(refs[0]), lines[0]);
    }

    #[test]
    fn shift_jis_with_one_invalid_byte_stays_shift_jis() {
        let lines = [
            "さくら さくら やよいの そらは",
            "みわたす かぎり かすみか くもか",
            "においぞ いずる いざや いざや",
            "みにゆかん",
            "さくら さくら はなざかり",
        ];
        let mut samples = shift_jis(&lines);
        samples[1].insert(4, 0xA0);
        let refs: Vec<&[u8]> = samples.iter().map(Vec::as_slice).collect();
        let dec = TextDecoder::resolve(&refs, None);
        assert_eq!(dec.name(), "Shift_JIS");
        assert_eq!(dec.decode(refs[0]), lines[0]);
    }
}
