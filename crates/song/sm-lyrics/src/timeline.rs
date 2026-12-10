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

/// Soft character limit per line when inferring line breaks in an unmarked stream.
pub const COMFORTABLE_LINE_CHARS: usize = 40;

/// Character width past which a marked line is treated as a runaway unmarked stretch.
pub const RUNAWAY_LINE_CHARS: usize = 100;

/// Multiple of a runaway line's median inter-syllable gap that counts as a phrase pause.
const PHRASE_GAP_MULTIPLE: u64 = 3;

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

    /// Number of pages (how many screen clears occur, plus one when non-empty).
    #[must_use]
    pub fn page_count(&self) -> usize {
        self.lines
            .last()
            .map_or(0, |line| usize::from(line.page) + 1)
    }

    /// All lyric text, one line per line, for search indexing and debugging.
    #[must_use]
    pub fn plain_text(&self) -> String {
        self.lines
            .iter()
            .map(LyricLine::text)
            .collect::<Vec<_>>()
            .join("\n")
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

    /// Index of the line actively being sung at `now_us` (`start_us <= now_us < end_us`), or
    /// `None` between lines.
    #[must_use]
    pub fn line_containing(&self, now_us: u64) -> Option<usize> {
        self.lines
            .iter()
            .position(|line| now_us >= line.start_us && now_us < line.end_us)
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
        preview_of(
            self.lines
                .iter()
                .map(|line| (line.text(), line.contact_redacted)),
            limit,
        )
    }
}

/// [`LyricTimeline::preview`] over `(text, contact_redacted)` pairs, skipping blank lines without
/// spending the banner skip budget.
#[must_use]
pub fn preview_of<T: AsRef<str>>(
    lines: impl IntoIterator<Item = (T, bool)>,
    limit: usize,
) -> Vec<String> {
    let mut out = Vec::with_capacity(limit);
    let mut skipped = 0_usize;
    for (text, contact_redacted) in lines {
        if out.len() == limit {
            break;
        }
        let trimmed = text.as_ref().trim();
        if trimmed.is_empty() {
            continue;
        }
        if out.is_empty()
            && skipped < MAX_BANNER_LINES
            && (contact_redacted || notices::looks_like_a_banner(trimmed))
        {
            skipped += 1;
            continue;
        }
        out.push(truncate_preview(trimmed, PREVIEW_MAX_CHARS));
    }
    out
}

/// [`LyricTimeline::preview`] over stored plain text produced by [`LyricTimeline::plain_text`].
///
/// Lines containing [`redact::MASK`] are treated as contact-redacted.
#[must_use]
pub fn preview_of_plain_text(text: &str, limit: usize) -> Vec<String> {
    preview_of(
        text.split('\n')
            .map(|line| (line, line.contains(redact::MASK))),
        limit,
    )
}

fn truncate_preview(value: &str, max: usize) -> String {
    if value.chars().count() <= max {
        return value.to_owned();
    }
    let mut out: String = value.chars().take(max).collect();
    out.push('…');
    out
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
    /// When `true`, marked lines exceeding `runaway_line_chars` are split after grouping at the
    /// widest phrase pauses (3× median inter-syllable gap) instead of greedily at `runaway_line_chars`.
    pub split_runaway_by_gap: bool,
    /// When `true`, unmarked lines only wrap on `max_line_chars` at a word boundary; when `false`,
    /// unmarked lines wrap as soon as `max_line_chars` is exceeded.
    pub break_unmarked_at_word_only: bool,
}

impl Default for BuildOptions {
    fn default() -> Self {
        Self {
            max_gap_us: 1_200_000,
            max_line_chars: COMFORTABLE_LINE_CHARS,
            runaway_line_chars: 64,
            max_hold_us: Some(1_000_000),
            default_hold_us: 1_000_000,
            trim_banners: true,
            drop_contact_only_lines: true,
            trim_line_whitespace: true,
            split_runaway_by_gap: false,
            break_unmarked_at_word_only: true,
        }
    }
}

fn starts_word(before: Option<&RawSyllable>, raw: &RawSyllable) -> bool {
    raw.text.starts_with(char::is_whitespace)
        || before.is_none_or(|b| b.text.ends_with(char::is_whitespace))
}

fn ends_word(text: &str) -> bool {
    text.chars().next_back().is_some_and(|c| {
        c.is_whitespace() || c == SYLLABLE_DIVIDER || matches!(c, '.' | ',' | '!' | '?' | ';' | ':')
    })
}

fn split_points(
    widths: &[usize],
    gaps_us: &[u64],
    breakable: &[bool],
    budget: usize,
    min_gap_us: u64,
) -> Vec<usize> {
    let mut cuts = Vec::new();
    let mut pending = vec![(0_usize, widths.len())];
    while let Some((lo, hi)) = pending.pop() {
        let width: usize = widths[lo..hi].iter().sum();
        if width <= budget {
            continue;
        }
        let mut before = 0_usize;
        let mut best: Option<(usize, u64, usize)> = None;
        for at in lo..hi {
            if at > lo && breakable[at] && gaps_us[at] >= min_gap_us {
                let off_middle = (2 * before).abs_diff(width);
                let better = best.is_none_or(|(_, gap, other)| {
                    gaps_us[at] > gap || (gaps_us[at] == gap && off_middle < other)
                });
                if better {
                    best = Some((at, gaps_us[at], off_middle));
                }
            }
            before += widths[at];
        }
        let Some((at, _, _)) = best else { continue };
        cuts.push(at);
        pending.push((lo, at));
        pending.push((at, hi));
    }
    cuts.sort_unstable();
    cuts
}

fn phrase_gap_us(gaps_us: &[u64]) -> u64 {
    let mut sorted: Vec<u64> = gaps_us.iter().skip(1).copied().collect();
    if sorted.is_empty() {
        return 0;
    }
    sorted.sort_unstable();
    sorted[sorted.len() / 2].saturating_mul(PHRASE_GAP_MULTIPLE)
}

fn split_runaway(
    page: u16,
    group: Vec<RawSyllable>,
    options: &BuildOptions,
) -> Vec<(u16, Vec<RawSyllable>)> {
    let widths: Vec<usize> = group.iter().map(|r| r.text.chars().count()).collect();
    if widths.iter().sum::<usize>() <= options.runaway_line_chars {
        return vec![(page, group)];
    }

    let gaps_us: Vec<u64> = group
        .iter()
        .enumerate()
        .map(|(i, raw)| match i.checked_sub(1) {
            Some(prev) => raw.time_us.saturating_sub(group[prev].time_us),
            None => 0,
        })
        .collect();

    let mut breakable: Vec<bool> = group
        .iter()
        .enumerate()
        .map(|(i, raw)| {
            raw.text.starts_with(char::is_whitespace)
                || i.checked_sub(1).is_some_and(|p| ends_word(&group[p].text))
        })
        .collect();
    if !breakable[1..].contains(&true) {
        breakable.fill(true);
    }

    let cuts = split_points(
        &widths,
        &gaps_us,
        &breakable,
        options.max_line_chars,
        phrase_gap_us(&gaps_us),
    );

    let mut out = Vec::with_capacity(cuts.len() + 1);
    let mut rest = group;
    for at in cuts.into_iter().rev() {
        let tail = rest.split_off(at);
        out.push((page, tail));
    }
    out.push((page, rest));
    out.reverse();
    out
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
    raws.retain(|r| !r.text.is_empty() || r.break_before != LineBreak::None);
    if raws.is_empty() {
        return LyricTimeline::default();
    }
    raws.sort_by_key(|r| r.time_us);

    let marked = raws.iter().any(|r| r.break_before != LineBreak::None);
    let word_ends = divide_syllables(&mut raws, marked);

    let mut groups: Vec<(u16, Vec<RawSyllable>)> = Vec::new();
    let mut current: Vec<RawSyllable> = Vec::new();
    let mut chars = 0_usize;
    let mut page = 0_u16;
    let mut prev_time_us: Option<u64> = None;

    for raw in raws {
        let len = raw.text.chars().count();
        let mut start_new_line = false;
        let mut start_new_page = false;

        if marked {
            match raw.break_before {
                LineBreak::Page => {
                    start_new_line = true;
                    start_new_page = true;
                }
                LineBreak::Line => start_new_line = true,
                LineBreak::None => {
                    if !options.split_runaway_by_gap
                        && let Some(last) = current.last()
                        && chars + len > options.runaway_line_chars
                        && starts_word(Some(last), &raw)
                    {
                        start_new_line = true;
                    }
                }
            }
        } else if let Some(prev) = prev_time_us {
            let gap = raw.time_us.saturating_sub(prev);
            let too_long = chars + len > options.max_line_chars
                && (!options.break_unmarked_at_word_only
                    || current
                        .last()
                        .is_some_and(|last| starts_word(Some(last), &raw)));
            start_new_line = gap >= options.max_gap_us || too_long;
        }

        if start_new_line && !current.is_empty() {
            groups.push((page, std::mem::take(&mut current)));
            chars = 0;
        }
        if start_new_page && !groups.is_empty() {
            page = page.saturating_add(1);
        }
        if raw.text.is_empty() {
            prev_time_us = Some(raw.time_us);
            continue;
        }
        chars += len;
        prev_time_us = Some(raw.time_us);
        current.push(raw);
    }
    if !current.is_empty() {
        groups.push((page, current));
    }

    if marked && options.split_runaway_by_gap {
        groups = groups
            .into_iter()
            .flat_map(|(line_page, group)| split_runaway(line_page, group, options))
            .collect();
    }

    let all_times: Vec<u64> = groups
        .iter()
        .flat_map(|(_, g)| g.iter().map(|r| r.time_us))
        .collect();

    let mut lines: Vec<LyricLine> = Vec::with_capacity(groups.len());
    let mut flat_index = 0_usize;
    for (line_page, group) in groups {
        let count = group.len();
        let mut syllables: Vec<Syllable> = Vec::with_capacity(count);
        for (j, raw) in group.into_iter().enumerate() {
            let start_us = raw.time_us;
            let next_any = all_times
                .get(flat_index + 1)
                .copied()
                .filter(|&t| t > start_us);
            let is_last_in_line = j + 1 == count;
            let natural = if is_last_in_line {
                match (options.max_hold_us, next_any) {
                    (Some(max_hold), Some(next)) => start_us.saturating_add(max_hold).min(next),
                    (Some(max_hold), None) => start_us.saturating_add(max_hold),
                    (None, Some(next)) => next,
                    (None, None) => start_us.saturating_add(options.default_hold_us),
                }
            } else {
                next_any.unwrap_or_else(|| start_us.saturating_add(options.default_hold_us))
            };
            let end_us = match raw.end_us.filter(|&e| e > start_us) {
                Some(explicit) => explicit.min(natural),
                None => natural,
            };
            let mut text = raw.text;
            if options.trim_line_whitespace {
                if j == 0 {
                    text = text.trim_start().to_owned();
                }
                if is_last_in_line {
                    text.truncate(text.trim_end().len());
                }
            } else if is_last_in_line && word_ends.divided() && text.ends_with(SYLLABLE_DIVIDER) {
                text.pop();
            }
            syllables.push(Syllable {
                text,
                start_us,
                end_us,
            });
            flat_index += 1;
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
        assert_eq!(tl.line_containing(1_200_000), Some(0));
        assert_eq!(tl.line_containing(500_000), None);
        assert_eq!(tl.next_line_from(1_500_000), Some(1));
        assert_eq!(tl.page_count(), 2);
        assert_eq!(tl.plain_text(), "Hello\nworld");
        assert_eq!(
            preview_of_plain_text("Karaoke by Example\n\nHello\nworld", 2),
            vec!["Hello", "world"]
        );
    }

    #[test]
    fn splits_runaway_marked_line_at_widest_phrase_pause() {
        let words = [
            "One ", "long ", "opening ", "phrase ", "of ", "words ", "here ", "and ", "now ",
            "the ", "second ", "phrase ", "comes ", "after ", "a ", "real ", "pause ", "in ",
            "the ", "singing ", "of ", "this ", "verse",
        ];
        let mut t = 0_u64;
        let raws: Vec<RawSyllable> = words
            .iter()
            .enumerate()
            .map(|(i, &w)| {
                if i == 9 {
                    t += 1_500_000;
                } else if i > 0 {
                    t += 200_000;
                }
                RawSyllable {
                    time_us: t,
                    text: w.to_owned(),
                    break_before: if i == 0 {
                        LineBreak::Line
                    } else {
                        LineBreak::None
                    },
                    end_us: None,
                }
            })
            .collect();
        let options = BuildOptions {
            runaway_line_chars: 100,
            max_line_chars: 40,
            max_hold_us: None,
            trim_banners: false,
            drop_contact_only_lines: false,
            trim_line_whitespace: false,
            split_runaway_by_gap: true,
            break_unmarked_at_word_only: false,
            ..BuildOptions::default()
        };
        let tl = build_timeline(raws, &options);
        assert_eq!(tl.line_count(), 2);
        assert!(tl.lines[0].text().starts_with("One "));
        assert!(tl.lines[1].text().starts_with("the "));
    }
}
