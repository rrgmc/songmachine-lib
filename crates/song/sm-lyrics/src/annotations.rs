//! Non-lyric musical notation in lyric streams: key signatures, `%` chord marks, and harmonica
//! tabs.

use std::collections::BTreeMap;

#[cfg(feature = "serde")]
use serde::{Deserialize, Serialize};

use crate::timeline::LineBreak;

/// Leading mark used for inline chord/annotation events.
pub const ANNOTATION_MARK: char = '%';

/// Leading mark used for line breaks in `<`-marked files.
pub const LINE_MARK: char = '<';

const MIN_JUDGED_EVENTS: usize = 16;
const ANNOTATION_SHARE_PERCENT: usize = 25;
const ANGLE_SHARE_PERCENT: usize = 90;
const TAB_SHARE_PERCENT: usize = 5;
const TAB_TRACK_SHARE_PERCENT: usize = 90;

const SHARP_KEYS: [&str; 7] = ["G", "D", "A", "E", "B", "F#", "C#"];
const FLAT_KEYS: [&str; 7] = ["F", "Bb", "Eb", "Ab", "Db", "Gb", "Cb"];

/// A `%`-marked chord symbol extracted from MIDI text/lyric events.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub struct ChordMark {
    /// Timestamp in microseconds from the start of the song.
    pub time_us: u64,
    /// Raw chord symbol text with leading `%` and surrounding whitespace removed.
    pub symbol: String,
}

/// Whole-file markup habits detected over a stream of lyric events.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Dialect {
    /// `<` at the start of an event opens a line.
    pub angle_starts_lines: bool,
    /// `%` at the start of an event marks an annotation rather than sung words.
    pub annotations_are_marked: bool,
    /// Harmonica tabs are stacked over syllables or placed on separate tracks.
    pub harmonica_tabs: bool,
}

impl Dialect {
    /// Measures file-level markup habits from the accepted lyric event payloads.
    #[must_use]
    pub fn of<'a>(texts: impl IntoIterator<Item = &'a str>) -> Self {
        let mut judged = 0_usize;
        let mut marked = 0_usize;
        let mut opened = 0_usize;
        let mut tabbed = 0_usize;
        for text in texts {
            let (_, body, _) = split_marks(text, Self::default());
            if body.chars().all(|ch| ch.is_control() || ch.is_whitespace()) {
                continue;
            }
            judged += 1;
            if stacks_a_tab(text) {
                tabbed += 1;
            }
            if opens_with(body, ANNOTATION_MARK) {
                marked += 1;
            } else if opens_with(body, LINE_MARK) {
                opened += 1;
            }
        }
        if judged < MIN_JUDGED_EVENTS {
            return Self::default();
        }
        let words = judged - marked;
        let angle_starts_lines = words > 0 && opened * 100 / words >= ANGLE_SHARE_PERCENT;
        Self {
            angle_starts_lines,
            annotations_are_marked: angle_starts_lines
                && marked * 100 / judged >= ANNOTATION_SHARE_PERCENT,
            harmonica_tabs: tabbed * 100 / judged >= TAB_SHARE_PERCENT,
        }
    }
}

/// Whether the first non-control character of `text` equals `mark`.
#[must_use]
pub fn opens_with(text: &str, mark: char) -> bool {
    text.chars()
        .find(|ch| !ch.is_control())
        .is_some_and(|ch| ch == mark)
}

/// Splits leading and trailing break marks (`\`, `/`, `\r`, `\n`, and leading `<` when enabled by
/// `dialect`) from `text`, skipping control-character padding.
#[must_use]
pub fn split_marks(text: &str, dialect: Dialect) -> (LineBreak, &str, LineBreak) {
    let mark = |c: char, leading: bool| match c {
        '\\' => Some(LineBreak::Page),
        '/' | '\r' | '\n' => Some(LineBreak::Line),
        LINE_MARK if leading && dialect.angle_starts_lines => Some(LineBreak::Line),
        c if c.is_control() => Some(LineBreak::None),
        _ => None,
    };
    let mut leading = LineBreak::None;
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        let Some(b) = mark(c, true) else { break };
        leading = leading.max(b);
        rest = &rest[c.len_utf8()..];
    }
    let mut trailing = LineBreak::None;
    while let Some(c) = rest.chars().next_back() {
        let Some(b) = mark(c, false) else { break };
        trailing = trailing.max(b);
        rest = &rest[..rest.len() - c.len_utf8()];
    }
    (leading, rest, trailing)
}

fn is_harmonica_tab(row: &str) -> bool {
    let row = row.trim_matches(|ch: char| ch.is_control() || ch.is_whitespace());
    let rest = row.trim_start_matches(['-', '+']);
    if row.len() - rest.len() > 2 {
        return false;
    }
    let digits = rest.chars().take_while(char::is_ascii_digit).count();
    let suffix = &rest[digits..];
    (1..=2).contains(&digits)
        && suffix.len() <= 3
        && suffix.chars().all(|ch| matches!(ch, 'b' | '\'' | 'o'))
}

fn stacks_a_tab(text: &str) -> bool {
    let rows = || text.split(['\n', '\r']);
    rows().any(is_harmonica_tab)
        && rows().any(|row| !is_harmonica_tab(row) && row.chars().any(char::is_alphabetic))
}

/// Identifies lyric tracks that consist almost entirely of harmonica tabs alongside at least one
/// non-tab lyric track.
#[must_use]
pub fn harmonica_tab_tracks<'a>(
    lyric_events: impl IntoIterator<Item = (usize, &'a str)>,
) -> Vec<usize> {
    let mut tracks: BTreeMap<usize, (usize, usize)> = BTreeMap::new();
    for (track, text) in lyric_events {
        if text.chars().all(|ch| ch.is_control() || ch.is_whitespace()) {
            continue;
        }
        let counts = tracks.entry(track).or_default();
        counts.0 += 1;
        let blank = |row: &str| row.chars().all(|ch| ch.is_control() || ch.is_whitespace());
        if text
            .split(['\n', '\r'])
            .all(|row| blank(row) || is_harmonica_tab(row))
        {
            counts.1 += 1;
        }
    }
    let is_tab_track = |&(events, tabs): &(usize, usize)| {
        events >= MIN_JUDGED_EVENTS && tabs * 100 / events >= TAB_TRACK_SHARE_PERCENT
    };
    if !tracks.values().any(|counts| !is_tab_track(counts)) {
        return Vec::new();
    }
    tracks
        .iter()
        .filter(|(_, counts)| is_tab_track(counts))
        .map(|(track, _)| *track)
        .collect()
}

/// Strips harmonica tab rows from a multi-row event payload.
#[must_use]
pub fn without_tabs(text: &str) -> String {
    text.split(['\n', '\r'])
        .filter(|row| !is_harmonica_tab(row))
        .collect()
}

fn is_key_signature(token: &str) -> bool {
    let Some((key, accidentals)) = token.split_once('=') else {
        return false;
    };
    let count = accidentals.chars().count();
    if key == "C" {
        return count == 0;
    }
    let position = |keys: &[&str]| keys.iter().position(|k| *k == key).map(|at| at + 1);
    if let Some(sharps) = position(&SHARP_KEYS) {
        return count == sharps && accidentals.chars().all(|ch| ch == '#');
    }
    if let Some(flats) = position(&FLAT_KEYS) {
        return count == flats && accidentals.chars().all(|ch| matches!(ch, '$' | 'b'));
    }
    false
}

/// Whether `token` is a bare run of `#` or `$` accidentals.
#[must_use]
pub fn is_accidental_run(token: &str) -> bool {
    !token.is_empty() && token.chars().all(|ch| matches!(ch, '#' | '$'))
}

fn separates_tokens(ch: char) -> bool {
    ch == '_' || ch.is_whitespace() || ch.is_control()
}

/// Splits `text` on annotation separators (`_`, whitespace, control chars), yielding `(offset, token)`.
pub fn annotation_tokens(text: &str) -> impl Iterator<Item = (usize, &str)> {
    text.split(separates_tokens)
        .filter(|token| !token.is_empty())
        .map(move |token| (token.as_ptr() as usize - text.as_ptr() as usize, token))
}

/// Returns the byte offset where a leading key-signature annotation ends, or `None`.
#[must_use]
pub fn key_annotation_end(text: &str) -> Option<usize> {
    let is_note = |token: &str| {
        let mut chars = token.chars();
        matches!(chars.next(), Some('A'..='G'))
            && matches!(chars.next(), None | Some('#' | 'b' | '$'))
            && chars.next().is_none()
    };
    let mut names_a_key = false;
    let mut listing_notes = false;
    for (at, token) in annotation_tokens(text) {
        if is_key_signature(token) {
            names_a_key = true;
        } else if token.eq_ignore_ascii_case("acid.") {
            listing_notes = true;
        } else if !(is_accidental_run(token) || (listing_notes && is_note(token))) {
            return names_a_key.then_some(at);
        }
    }
    names_a_key.then_some(text.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_key_annotations_and_harmonica_tabs() {
        assert_eq!(key_annotation_end("B=#####__C= "), Some(12));
        assert_eq!(key_annotation_end("G=# love"), Some(4));
        assert_eq!(key_annotation_end("G=## "), None);
        assert_eq!(without_tabs("-6\nHello"), "Hello");
    }

    #[test]
    fn detects_angle_and_annotation_dialect() {
        let events: Vec<&str> = (0..MIN_JUDGED_EVENTS)
            .map(|i| if i % 2 == 0 { "%SOL" } else { "<A LINE" })
            .collect();
        assert_eq!(
            Dialect::of(events.iter().copied()),
            Dialect {
                angle_starts_lines: true,
                annotations_are_marked: true,
                harmonica_tabs: false,
            }
        );
    }
}
