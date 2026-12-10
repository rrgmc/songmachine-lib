//! Rewriting shouted all-caps lyrics into sentence case while preserving syllable timestamps.

use crate::spacing::SYLLABLE_DIVIDER;
use crate::timeline::LyricLine;

const SHOUTED_MIN_LETTERS: usize = 20;
const SHOUTED_MIN_WORD: usize = 5;
const SHOUTED_MAX_LOWERCASE_PERCENT: usize = 8;

/// Rewrites all-caps lines into sentence case when the song as a whole is shouted.
///
/// Syllable timestamps are untouched; mixed-case lines (such as credits) and chord charts are left
/// unchanged.
pub fn recase_shouted(lines: &mut [LyricLine]) {
    let mut capitals = 0_usize;
    let mut lowercase = 0_usize;
    let mut longest_run = 0_usize;
    for line in lines.iter() {
        let mut run = 0_usize;
        for ch in line.syllables.iter().flat_map(|s| s.text.chars()) {
            lowercase += usize::from(ch.is_lowercase());
            capitals += usize::from(ch.is_uppercase());
            if ch.is_alphabetic() {
                run += 1;
                longest_run = longest_run.max(run);
            } else if ch != SYLLABLE_DIVIDER {
                run = 0;
            }
        }
    }
    if capitals < SHOUTED_MIN_LETTERS || longest_run < SHOUTED_MIN_WORD {
        return;
    }
    if lowercase * 100 >= (capitals + lowercase) * SHOUTED_MAX_LOWERCASE_PERCENT {
        return;
    }

    for line in lines {
        let (mut line_capitals, mut line_lowercase) = (0_usize, 0_usize);
        for ch in line.syllables.iter().flat_map(|s| s.text.chars()) {
            line_capitals += usize::from(ch.is_uppercase());
            line_lowercase += usize::from(ch.is_lowercase());
        }
        if line_capitals <= line_lowercase {
            continue;
        }
        let mut has_its_capital = false;
        for syllable in &mut line.syllables {
            let lowered = syllable.text.to_lowercase();
            if has_its_capital {
                syllable.text = lowered;
                continue;
            }
            let mut rebuilt = String::with_capacity(lowered.len());
            for ch in lowered.chars() {
                if !has_its_capital && ch.is_lowercase() {
                    rebuilt.extend(ch.to_uppercase());
                    has_its_capital = true;
                } else {
                    rebuilt.push(ch);
                }
            }
            syllable.text = rebuilt;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::timeline::Syllable;

    fn line(syllables: &[&str]) -> LyricLine {
        let syllables: Vec<Syllable> = (0_u64..)
            .zip(syllables)
            .map(|(i, text)| Syllable {
                text: (*text).to_owned(),
                start_us: i * 1_000_000,
                end_us: (i + 1) * 1_000_000,
            })
            .collect();
        LyricLine {
            start_us: syllables.first().map_or(0, |s| s.start_us),
            end_us: syllables.last().map_or(0, |s| s.end_us),
            page: 0,
            syllables,
            contact_redacted: false,
        }
    }

    #[test]
    fn recases_shouted_lines_and_preserves_mixed_case() {
        let mut lines = vec![
            line(&["By Ann"]),
            line(&["TWIN", "KLE ", "TWIN", "KLE"]),
            line(&["(LIT", "TLE) ", "STAR"]),
            line(&["HOW I WONDER WHAT YOU ARE"]),
        ];
        recase_shouted(&mut lines);
        assert_eq!(lines[0].text(), "By Ann");
        assert_eq!(lines[1].text(), "Twinkle twinkle");
        assert_eq!(lines[2].text(), "(Little) star");
        assert_eq!(lines[3].text(), "How i wonder what you are");
    }
}
