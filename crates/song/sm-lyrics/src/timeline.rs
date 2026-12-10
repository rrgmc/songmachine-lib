//! Microsecond lyric timeline types, line building, redaction, banner trimming, and preview.

#[cfg(feature = "serde")]
use serde::{Deserialize, Serialize};

use crate::notices;
use crate::recase;
use crate::redact;
use crate::spacing::{self, SYLLABLE_DIVIDER, WordEnds};

/// Maximum banner lines skipped at the start of a preview or trimmed from each end of a timeline.
pub const MAX_BANNER_LINES: usize = 8;

/// Maximum characters per line returned by [`LyricTimeline::preview`].
pub const PREVIEW_MAX_CHARS: usize = 120;

/// One timed sung fragment (syllable, word, or whole line) in microseconds.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub struct Syllable {
    /// Text to draw, preserving internal spacing.
    pub text: String,
    /// Start timestamp in microseconds from the start of the song.
    pub start_us: u64,
    /// End timestamp in microseconds from the start of the song.
    pub end_us: u64,
}

/// One timed line of lyrics in microseconds.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub struct LyricLine {
    /// Start timestamp in microseconds (matches first syllable).
    pub start_us: u64,
    /// End timestamp in microseconds (matches last syllable).
    pub end_us: u64,
    /// Page index incremented by `\` page breaks.
    #[cfg_attr(feature = "serde", serde(default))]
    pub page: u16,
    /// Ordered syllables making up this line.
    pub syllables: Vec<Syllable>,
    /// Whether contact details were masked in this line.
    #[cfg_attr(feature = "serde", serde(default))]
    pub contact_redacted: bool,
}

impl LyricLine {
    /// Joins all syllable texts in this line as written.
    #[must_use]
    pub fn text(&self) -> String {
        self.syllables.iter().map(|s| s.text.as_str()).collect()
    }
}

/// How finely a [`LyricTimeline`] is timed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "snake_case"))]
pub enum LyricGranularity {
    /// No lyrics present.
    None,
    /// Timed roughly one event per line (`syllables / lines <= 1.5`).
    LineLevel,
    /// Timed per syllable or word (`syllables / lines > 1.5`).
    SyllableLevel,
}

/// Break marker carried before or after a raw lyric event.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "snake_case"))]
pub enum LineBreak {
    /// Continues the current line.
    #[default]
    None,
    /// Starts a new line.
    Line,
    /// Starts a new page (and a new line).
    Page,
}

/// One raw timed lyric fragment prior to line grouping and clean-ups.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawSyllable {
    /// Start timestamp in microseconds.
    pub time_us: u64,
    /// Cleaned fragment text.
    pub text: String,
    /// Break requested before this fragment.
    pub break_before: LineBreak,
    /// Explicit end timestamp in microseconds, if an empty event terminated this fragment.
    pub end_us: Option<u64>,
}

/// Complete microsecond lyric timeline for a song.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub struct LyricTimeline {
    /// Ordered lyric lines.
    pub lines: Vec<LyricLine>,
    /// Whether word boundaries were preserved or replaced with [`SYLLABLE_DIVIDER`].
    #[cfg_attr(feature = "serde", serde(default))]
    pub word_ends: WordEnds,
    /// Whether the source file marked line breaks explicitly.
    #[cfg_attr(feature = "serde", serde(default))]
    pub lines_are_marked: bool,
}

impl LyricTimeline {
    /// Whether this timeline has no lines.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.lines.is_empty()
    }

    /// Number of lines in the timeline.
    #[must_use]
    pub fn line_count(&self) -> usize {
        self.lines.len()
    }

    /// Total number of syllables across all lines.
    #[must_use]
    pub fn syllable_count(&self) -> usize {
        self.lines.iter().map(|line| line.syllables.len()).sum()
    }

    /// Timing granularity of the timeline.
    #[must_use]
    pub fn granularity(&self) -> LyricGranularity {
        if self.lines.is_empty() {
            return LyricGranularity::None;
        }
        if self.syllable_count() as f64 / self.lines.len() as f64 > 1.5 {
            LyricGranularity::SyllableLevel
        } else {
            LyricGranularity::LineLevel
        }
    }

    /// Every syllable's start timestamp in microseconds.
    #[must_use]
    pub fn syllable_times_us(&self) -> Vec<u64> {
        self.lines
            .iter()
            .flat_map(|line| &line.syllables)
            .map(|syllable| syllable.start_us)
            .collect()
    }

    /// Every syllable's start timestamp in whole milliseconds (clamped to `u32::MAX`).
    #[must_use]
    pub fn syllable_times_ms(&self) -> Vec<u32> {
        self.lines
            .iter()
            .flat_map(|line| &line.syllables)
            .map(|syllable| u32::try_from(syllable.start_us / 1_000).unwrap_or(u32::MAX))
            .collect()
    }

    /// Every line's start timestamp in whole milliseconds (clamped to `u32::MAX`).
    #[must_use]
    pub fn line_starts_ms(&self) -> Vec<u32> {
        self.lines
            .iter()
            .map(|line| u32::try_from(line.start_us / 1_000).unwrap_or(u32::MAX))
            .collect()
    }

    /// Index of the first line that has not ended at `now_us` (`end_us > now_us`).
    #[must_use]
    pub fn line_at(&self, now_us: u64) -> Option<usize> {
        let idx = self.lines.partition_point(|line| line.end_us <= now_us);
        (idx < self.lines.len()).then_some(idx)
    }

    /// Index of the first line starting at or after `now_us` (`start_us >= now_us`).
    #[must_use]
    pub fn next_line_from(&self, now_us: u64) -> Option<usize> {
        let idx = self.lines.partition_point(|line| line.start_us < now_us);
        (idx < self.lines.len()).then_some(idx)
    }

    /// Returns up to `limit` preview lines, skipping up to [`MAX_BANNER_LINES`] leading banners or
    /// redacted lines and truncating each line to [`PREVIEW_MAX_CHARS`] characters.
    #[must_use]
    pub fn preview(&self, limit: usize) -> Vec<String> {
        if limit == 0 {
            return Vec::new();
        }
        let skip = self
            .lines
            .iter()
            .take(MAX_BANNER_LINES)
            .take_while(|line| line.contact_redacted || notices::looks_like_a_banner(&line.text()))
            .count();
        self.lines[skip..]
            .iter()
            .map(|line| {
                let text = line.text();
                let trimmed = text.trim();
                let mut out: String = trimmed.chars().take(PREVIEW_MAX_CHARS).collect();
                if trimmed.chars().count() > PREVIEW_MAX_CHARS {
                    out.push('…');
                }
                out
            })
            .filter(|line| !line.is_empty())
            .take(limit)
            .collect()
    }
}

/// Options controlling how [`build_timeline`] groups, times, and cleans lines.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BuildOptions {
    /// Pause in microseconds that starts a new line in an unmarked file (default 1.2 s).
    pub max_gap_us: u64,
    /// Soft character limit per line in an unmarked file (default 40).
    pub max_line_chars: usize,
    /// Soft character limit before splitting a runaway marked line at a word boundary (default 64).
    pub runaway_line_chars: usize,
    /// Optional cap on how long the last syllable of a line is held (e.g. `Some(1_000_000)` for
    /// 1 s; `None` lets it run to the next syllable in the song).
    pub max_hold_us: Option<u64>,
    /// Default hold duration for the final syllable of the song (default 1.0 s).
    pub default_hold_us: u64,
    /// Whether to trim banners and redacted lines from both ends of the timeline.
    pub trim_banners: bool,
    /// Whether to drop lines that hold no alphanumeric characters left after contact redaction.
    pub drop_contact_only_lines: bool,
    /// Whether to trim leading/trailing whitespace on line boundaries and drop emptied syllables.
    pub trim_line_whitespace: bool,
}

impl Default for BuildOptions {
    fn default() -> Self {
        Self {
            max_gap_us: 1_200_000,
            max_line_chars: 40,
            runaway_line_chars: 64,
            max_hold_us: Some(1_000_000),
            default_hold_us: 1_000_000,
            trim_banners: true,
            drop_contact_only_lines: true,
            trim_line_whitespace: true,
        }
    }
}

fn starts_word(before: Option<&RawSyllable>, raw: &RawSyllable) -> bool {
    raw.text.starts_with(char::is_whitespace)
        || before.is_none_or(|b| b.text.ends_with(char::is_whitespace))
}

fn divide_syllables(raws: &mut [RawSyllable], marked: bool) -> WordEnds {
    let texts: Vec<&str> = raws.iter().map(|r| r.text.as_str()).collect();
    if spacing::spaces_every_syllable(&texts) {
        for raw in raws {
            if raw.text.ends_with(' ') {
                raw.text.pop();
                raw.text.push(SYLLABLE_DIVIDER);
            }
        }
        WordEnds::EverySyllableSpaced
    } else if !marked && spacing::spaces_no_syllable(&texts) {
        for raw in raws {
            if !raw.text.ends_with(char::is_whitespace) {
                raw.text.push(SYLLABLE_DIVIDER);
            }
        }
        WordEnds::NoneSpaced
    } else {
        WordEnds::AsWritten
    }
}

/// Groups raw syllables into timed lines, applying word-end division, redaction, legal-notice
/// filtering, optional banner trimming, and shouted-text recasing.
#[must_use]
pub fn build_timeline(mut raws: Vec<RawSyllable>, options: &BuildOptions) -> LyricTimeline {
    let marked = raws.iter().any(|r| r.break_before != LineBreak::None);
    let word_ends = divide_syllables(&mut raws, marked);

    let mut groups: Vec<(u16, Vec<RawSyllable>)> = Vec::new();
    let mut current: Vec<RawSyllable> = Vec::new();
    let mut chars = 0_usize;
    let mut page = 0_u16;

    for raw in raws {
        let len = raw.text.chars().count();
        let new_line = match current.last() {
            None => false,
            Some(last) if marked => {
                raw.break_before != LineBreak::None
                    || (chars + len > options.runaway_line_chars && starts_word(Some(last), &raw))
            }
            Some(last) => {
                let gap = raw.time_us.saturating_sub(last.time_us);
                gap >= options.max_gap_us
                    || (chars + len > options.max_line_chars && starts_word(Some(last), &raw))
            }
        };
        if new_line {
            groups.push((page, std::mem::take(&mut current)));
            chars = 0;
            if raw.break_before == LineBreak::Page {
                page = page.saturating_add(1);
            }
        }
        chars += len;
        current.push(raw);
    }
    if !current.is_empty() {
        groups.push((page, current));
    }

    let starts: Vec<u64> = groups
        .iter()
        .map(|(_, g)| g.first().map_or(0, |r| r.time_us))
        .collect();

    let mut lines: Vec<LyricLine> = Vec::with_capacity(groups.len());
    for (i, (line_page, group)) in groups.into_iter().enumerate() {
        let next_line = starts.get(i + 1).copied();
        let count = group.len();
        let mut syllables: Vec<Syllable> = Vec::with_capacity(count);
        let times: Vec<u64> = group.iter().map(|r| r.time_us).collect();
        for (j, raw) in group.into_iter().enumerate() {
            let start_us = times[j];
            let natural = match times.get(j + 1) {
                Some(&next) => next,
                None => match (options.max_hold_us, next_line) {
                    (Some(max_hold), Some(next)) => start_us.saturating_add(max_hold).min(next),
                    (Some(max_hold), None) => start_us.saturating_add(max_hold),
                    (None, Some(next)) => next,
                    (None, None) => start_us.saturating_add(options.default_hold_us),
                },
            };
            let end_us = raw.end_us.map_or(natural, |e| e.min(natural)).max(start_us);
            let mut text = raw.text;
            if options.trim_line_whitespace {
                if j == 0 {
                    text = text.trim_start().to_owned();
                }
                if j + 1 == count {
                    text.truncate(text.trim_end().len());
                }
            } else if j + 1 == count && word_ends.divided() && text.ends_with(SYLLABLE_DIVIDER) {
                text.pop();
            }
            syllables.push(Syllable {
                text,
                start_us,
                end_us,
            });
        }
        let mut line = LyricLine {
            start_us: 0,
            end_us: 0,
            page: line_page,
            syllables,
            contact_redacted: false,
        };
        let redacted = redact_contact_details(&mut line);
        line.contact_redacted = redacted;
        if options.trim_line_whitespace {
            line.syllables.retain(|s| !s.text.is_empty());
        }
        let text = line.text();
        if notices::is_only_a_legal_notice(&text)
            || (options.drop_contact_only_lines
                && redacted
                && !text.chars().any(char::is_alphanumeric))
        {
            continue;
        }
        if let (Some(first), Some(last)) = (line.syllables.first(), line.syllables.last()) {
            line.start_us = first.start_us;
            line.end_us = last.end_us;
            lines.push(line);
        }
    }

    if options.trim_banners {
        lines = trim_banners(lines);
    }
    recase::recase_shouted(&mut lines);

    LyricTimeline {
        lines,
        word_ends,
        lines_are_marked: marked,
    }
}

/// Drops up to [`MAX_BANNER_LINES`] leading and trailing banner or contact-redacted lines.
#[must_use]
pub fn trim_banners(mut lines: Vec<LyricLine>) -> Vec<LyricLine> {
    let is_banner =
        |line: &LyricLine| line.contact_redacted || notices::looks_like_a_banner(&line.text());
    let leading = lines
        .iter()
        .take(MAX_BANNER_LINES)
        .take_while(|line| is_banner(line))
        .count();
    lines.drain(..leading);
    let trailing = lines
        .iter()
        .rev()
        .take(MAX_BANNER_LINES)
        .take_while(|line| is_banner(line))
        .count();
    lines.truncate(lines.len() - trailing);
    lines
}

/// Masks any contact details across `line`'s syllables in place, returning whether any were found.
pub fn redact_contact_details(line: &mut LyricLine) -> bool {
    let text = line.text();
    let spans = redact::contact_spans(&text);
    if spans.is_empty() {
        return false;
    }
    let mut offset = 0_usize;
    for syllable in &mut line.syllables {
        let start = offset;
        let end = start + syllable.text.len();
        offset = end;

        let mut rebuilt = String::new();
        let mut cursor = start;
        for span in &spans {
            if span.end <= start || span.start >= end {
                continue;
            }
            rebuilt.push_str(&text[cursor..span.start.max(start)]);
            if span.start >= start {
                rebuilt.push_str(redact::MASK);
            }
            cursor = span.end.min(end);
        }
        rebuilt.push_str(&text[cursor..end]);
        syllable.text = rebuilt;
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_pages_trims_banners_and_queries_by_microseconds() {
        let raws = vec![
            RawSyllable {
                time_us: 0,
                text: "Karaoke by Example".to_owned(),
                break_before: LineBreak::Line,
                end_us: None,
            },
            RawSyllable {
                time_us: 1_000_000,
                text: "Hel".to_owned(),
                break_before: LineBreak::Line,
                end_us: None,
            },
            RawSyllable {
                time_us: 1_500_000,
                text: "lo ".to_owned(),
                break_before: LineBreak::None,
                end_us: None,
            },
            RawSyllable {
                time_us: 2_000_000,
                text: "world".to_owned(),
                break_before: LineBreak::Page,
                end_us: None,
            },
        ];
        let tl = build_timeline(raws, &BuildOptions::default());
        assert_eq!(tl.line_count(), 2);
        assert_eq!(tl.lines[0].text(), "Hello");
        assert_eq!(tl.lines[1].text(), "world");
        assert_eq!(tl.lines[1].page, tl.lines[0].page + 1);
        assert_eq!(tl.line_at(1_200_000), Some(0));
        assert_eq!(tl.line_at(2_000_000), Some(1));
        assert_eq!(tl.next_line_from(1_500_000), Some(1));
    }
}
