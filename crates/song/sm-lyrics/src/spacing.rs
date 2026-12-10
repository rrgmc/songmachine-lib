//! Underscore space-mark resolution and whole-file word-end classification.

#[cfg(feature = "serde")]
use serde::{Deserialize, Serialize};

/// Meaning of an underscore run inside a syllable's text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpaceMark {
    /// Elided space between alphanumeric characters (`Se_a` -> `Se a`).
    Elided,
    /// Canceled trailing space (`MEL_ ` -> `MEL`).
    Canceled,
    /// Stray underscore whose surrounding spacing is kept as written.
    Stray,
}

/// How a file marks word boundaries across its syllables.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "snake_case"))]
pub enum WordEnds {
    /// Word boundaries are written normally.
    #[default]
    AsWritten,
    /// Every syllable carries a trailing space, replaced with [`SYLLABLE_DIVIDER`].
    EverySyllableSpaced,
    /// No syllables carry spaces in a spaced script, separated with [`SYLLABLE_DIVIDER`].
    NoneSpaced,
}

impl WordEnds {
    /// Whether syllables are separated with [`SYLLABLE_DIVIDER`] rather than normal word spaces.
    #[must_use]
    pub fn divided(self) -> bool {
        self != Self::AsWritten
    }
}

/// Six-per-em space used to separate syllables when word boundaries cannot be determined.
pub const SYLLABLE_DIVIDER: char = '\u{2006}';

const MARK: char = '_';
const MIN_JUDGED_SYLLABLES: usize = 32;
const WORD_END_SHARE_PERCENT: usize = 95;
const MAX_JUDGED_MEAN_HUNDREDTHS: usize = 300;
const MAX_JUDGED_MEAN_WITH_FEW_LONG_HUNDREDTHS: usize = 365;
const LONG_FRAGMENT_CHARS: usize = 7;
const MAX_LONG_FRAGMENT_SHARE_PERCENT: usize = 4;
const MAX_SPACED_SHARE_PERCENT: usize = 5;

/// Lists every underscore space mark in `text`, in order.
#[must_use]
pub fn marks(text: &str) -> Vec<SpaceMark> {
    if !text.contains(MARK) {
        return Vec::new();
    }
    let chars: Vec<char> = text.chars().collect();
    let mut out = Vec::new();
    walk(&chars, |mark, _, _| out.push(mark));
    out
}

/// Resolves underscore space marks in a syllable's text into the spacing they request.
#[must_use]
pub fn resolve(text: &str) -> String {
    if !text.contains(MARK) {
        return text.to_owned();
    }
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut copied = 0_usize;
    walk(&chars, |mark, start, end| {
        out.extend(chars.get(copied..start).unwrap_or_default());
        if mark == SpaceMark::Elided {
            out.push(' ');
        }
        copied = if mark == SpaceMark::Canceled {
            chars.len()
        } else {
            end
        };
    });
    out.extend(chars.get(copied..).unwrap_or_default());
    out
}

fn walk(chars: &[char], mut found: impl FnMut(SpaceMark, usize, usize)) {
    let mut i = 0;
    while i < chars.len() {
        if chars[i] != MARK {
            i += 1;
            continue;
        }
        let start = i;
        while i < chars.len() && chars[i] == MARK {
            i += 1;
        }
        let before = start.checked_sub(1).map(|p| chars[p]);
        let after = chars.get(i).copied();
        let mark = match (before, after) {
            (Some(b), Some(a)) if b.is_alphanumeric() && a.is_alphanumeric() => SpaceMark::Elided,
            _ if chars[i..].iter().all(|c| c.is_whitespace()) => SpaceMark::Canceled,
            _ => SpaceMark::Stray,
        };
        found(mark, start, i);
    }
}

/// Whether `texts` puts a trailing space after nearly every syllable without marking real word
/// boundaries.
#[must_use]
pub fn spaces_every_syllable(texts: &[&str]) -> bool {
    let mut judged = 0_usize;
    let mut word_ends = 0_usize;
    let mut body_chars = 0_usize;
    let mut long = 0_usize;
    for text in texts.iter().filter(|t| !t.is_empty()) {
        if text.starts_with(' ') {
            return false;
        }
        judged += 1;
        if text.ends_with(' ') {
            word_ends += 1;
        }
        let chars = text.trim_end().chars().count();
        body_chars += chars;
        if chars >= LONG_FRAGMENT_CHARS {
            long += 1;
        }
    }
    if judged < MIN_JUDGED_SYLLABLES || word_ends * 100 < judged * WORD_END_SHARE_PERCENT {
        return false;
    }
    body_chars * 100 < judged * MAX_JUDGED_MEAN_HUNDREDTHS
        || (body_chars * 100 < judged * MAX_JUDGED_MEAN_WITH_FEW_LONG_HUNDREDTHS
            && long * 100 < judged * MAX_LONG_FRAGMENT_SHARE_PERCENT)
}

/// Whether `texts` omits nearly all spaces in a script that writes words with spaces.
#[must_use]
pub fn spaces_no_syllable(texts: &[&str]) -> bool {
    if texts.len() < MIN_JUDGED_SYLLABLES {
        return false;
    }
    let mut spaced = 0_usize;
    for text in texts {
        if text.chars().any(writes_without_spaces) {
            return false;
        }
        if text.contains(char::is_whitespace) {
            spaced += 1;
        }
    }
    spaced * 100 <= texts.len() * MAX_SPACED_SHARE_PERCENT
}

fn writes_without_spaces(c: char) -> bool {
    matches!(
        c,
        '\u{0E00}'..='\u{0EFF}'
            | '\u{1000}'..='\u{109F}'
            | '\u{1100}'..='\u{11FF}'
            | '\u{1780}'..='\u{17FF}'
            | '\u{3040}'..='\u{30FF}'
            | '\u{3130}'..='\u{318F}'
            | '\u{3400}'..='\u{9FFF}'
            | '\u{AC00}'..='\u{D7AF}'
            | '\u{F900}'..='\u{FAFF}'
            | '\u{FF61}'..='\u{FF9F}'
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_elided_canceled_and_stray_underscores() {
        assert_eq!(resolve("Se_a"), "Se a");
        assert_eq!(resolve("MEL_ "), "MEL");
        assert_eq!(resolve("_a "), "a ");
        assert_eq!(marks("a_b_ "), vec![SpaceMark::Elided, SpaceMark::Canceled]);
    }

    #[test]
    fn classifies_missing_word_boundaries() {
        let spaced = vec!["la "; 40];
        assert!(spaces_every_syllable(&spaced));
        assert!(!spaces_every_syllable(&vec!["wonderful "; 40]));

        let bare = vec!["la"; 40];
        assert!(spaces_no_syllable(&bare));
        assert!(!spaces_no_syllable(&vec!["\u{3053}"; 40]));
    }
}
