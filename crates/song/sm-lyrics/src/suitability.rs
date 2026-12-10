//! Shared `lyrics` and `sync` suitability rubric (0–3 each), credit/chord-chart detection, and
//! syllable-to-note sync alignment.

#[cfg(feature = "serde")]
use serde::{Deserialize, Serialize};

use crate::timeline::{LyricGranularity, LyricTimeline};

/// Maximum points for each lyric suitability component (`lyrics` and `sync`).
pub const LYRICS_COMPONENT_MAX: u8 = 3;

/// Thresholds controlling the shared lyrics and sync suitability rubric.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SuitabilityThresholds {
    /// Window in milliseconds for a syllable to count as synced to a note onset.
    pub sync_window_ms: u64,
    /// Minimum sync alignment ratio below which [`LyricsWarningCode::PoorLyricSync`] fires.
    pub poor_sync_alignment: f32,
    /// Minimum non-credit syllables before lyrics are considered negligible.
    pub min_lyric_syllables: usize,
    /// Minimum fraction of song duration spanned by lyrics before considered partial/negligible.
    pub min_lyric_coverage: f32,
    /// Syllable count below which lyrics are considered sparse.
    pub sparse_lyric_syllables: usize,
    /// Coverage fraction below which lyrics are considered sparse.
    pub sparse_lyric_coverage: f32,
    /// Minimum sung span in milliseconds before considered too brief.
    pub min_sung_ms: u64,
    /// Minimum chord-only lines required to classify a lyric track as a chord chart.
    pub min_chord_lines: usize,
    /// Minimum fraction of judged lines that must be chord-only to classify as a chord chart.
    pub chord_chart_share: f32,
}

impl Default for SuitabilityThresholds {
    fn default() -> Self {
        Self {
            sync_window_ms: 120,
            poor_sync_alignment: 0.5,
            min_lyric_syllables: 20,
            min_lyric_coverage: 0.15,
            sparse_lyric_syllables: 60,
            sparse_lyric_coverage: 0.40,
            min_sung_ms: 45_000,
            min_chord_lines: 8,
            chord_chart_share: 0.80,
        }
    }
}

/// Scores for the two shared lyric suitability components (`0..=3` each).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub struct LyricsBreakdown {
    /// Presence, quantity, granularity, and word-boundary score (0–3).
    pub lyrics: u8,
    /// Timing alignment score against the musical notes (0–3).
    pub sync: u8,
}

impl LyricsBreakdown {
    /// Sum of both components (`0..=6`).
    #[must_use]
    pub fn total(&self) -> u8 {
        self.lyrics + self.sync
    }
}

/// Shared warning codes emitted by [`assess`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "snake_case"))]
pub enum LyricsWarningCode {
    /// No lyrics found.
    NoLyrics,
    /// Too few non-credit syllables to be singable.
    NegligibleLyrics,
    /// Lyrics cover only a small portion of the song.
    PartialLyrics,
    /// Lyric track contains chord symbols rather than words.
    ChordNamesOnly,
    /// Lyrics are thinner than a typical song.
    SparseLyrics,
    /// Total sung duration is shorter than the briefness threshold.
    BriefSinging,
    /// Every syllable or none is spaced, so syllables are drawn with a divider.
    NoWordBoundaries,
    /// Lyrics are timed a line at a time.
    LineLevelLyrics,
    /// Every syllable timestamp is zero.
    LyricsAllAtZero,
    /// Most syllables do not land near a note onset.
    PoorLyricSync,
}

/// One structured lyrics suitability warning.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub struct LyricsWarning {
    /// Stable machine-readable warning code.
    pub code: LyricsWarningCode,
    /// Human-readable explanation.
    pub message: String,
}

impl LyricsWarning {
    fn new(code: LyricsWarningCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}

/// Measured sung content of a [`LyricTimeline`] with credit lines excluded.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LyricContent {
    /// Non-credit syllables counted.
    pub syllables: usize,
    /// Milliseconds between the first and last non-credit syllable.
    pub sung_ms: u64,
    /// `sung_ms / duration_ms` clamped to `0.0..=1.0`.
    pub coverage: f32,
    /// Lines skipped as credits or contact-redacted.
    pub credit_lines: usize,
    /// Non-empty non-credit lines judged for chord-chart detection.
    pub judged_lines: usize,
    /// Judged lines consisting solely of chord symbols.
    pub chord_lines: usize,
}

impl LyricContent {
    /// Measures sung content across `timeline` against `duration_ms`.
    #[must_use]
    pub fn measure(timeline: &LyricTimeline, duration_ms: u64) -> Self {
        let (mut syllables, mut credit_lines, mut judged_lines, mut chord_lines) = (0, 0, 0, 0);
        let mut first: Option<u64> = None;
        let mut last = 0_u64;
        for line in &timeline.lines {
            let text = line.text();
            if line.contact_redacted || is_credit_line(&text) {
                credit_lines += 1;
                continue;
            }
            if line.syllables.is_empty() {
                continue;
            }
            if !text.trim().is_empty() {
                judged_lines += 1;
                if is_chord_symbol(&text) {
                    chord_lines += 1;
                }
            }
            syllables += line.syllables.len();
            let (start, end) = (line.start_us / 1_000, line.end_us / 1_000);
            first = Some(first.map_or(start, |f| f.min(start)));
            last = last.max(end);
        }
        let sung_ms = match first {
            Some(first) if last > first => last - first,
            _ => 0,
        };
        let coverage = if duration_ms > 0 {
            sung_ms as f32 / duration_ms as f32
        } else {
            0.0
        };
        Self {
            syllables,
            sung_ms,
            coverage: coverage.clamp(0.0, 1.0),
            credit_lines,
            judged_lines,
            chord_lines,
        }
    }

    /// Whether the judged lines are mostly chord symbols.
    #[must_use]
    pub fn is_chord_chart(&self, thresholds: &SuitabilityThresholds) -> bool {
        self.chord_lines >= thresholds.min_chord_lines
            && self.chord_lines as f32 >= self.judged_lines as f32 * thresholds.chord_chart_share
    }

    /// Whether there are too few syllables or too little coverage to be singable.
    #[must_use]
    pub fn is_negligible(&self, thresholds: &SuitabilityThresholds) -> bool {
        self.syllables < thresholds.min_lyric_syllables
            || self.coverage < thresholds.min_lyric_coverage
    }

    /// Whether lyrics are thinner than a normal song.
    #[must_use]
    pub fn is_sparse(&self, thresholds: &SuitabilityThresholds) -> bool {
        self.syllables < thresholds.sparse_lyric_syllables
            || self.coverage < thresholds.sparse_lyric_coverage
    }

    /// Whether the sung span is shorter than [`SuitabilityThresholds::min_sung_ms`].
    #[must_use]
    pub fn is_too_brief(&self, thresholds: &SuitabilityThresholds) -> bool {
        self.sung_ms < thresholds.min_sung_ms
    }

    fn unsingable(
        &self,
        duration_ms: u64,
        thresholds: &SuitabilityThresholds,
    ) -> (LyricsWarningCode, String) {
        let credits = match self.credit_lines {
            0 => String::new(),
            1 => " (1 line looked like credits and was not counted)".to_owned(),
            n => format!(" ({n} lines looked like credits and were not counted)"),
        };
        if self.syllables < thresholds.min_lyric_syllables {
            return (
                LyricsWarningCode::NegligibleLyrics,
                format!(
                    "only {} syllable(s) of lyrics, covering {:.0}% of the song; there is nothing \
                     to sing along to{credits}",
                    self.syllables,
                    self.coverage * 100.0
                ),
            );
        }
        (
            LyricsWarningCode::PartialLyrics,
            format!(
                "the words stop after {:.0}% of the song — {} syllable(s), ending around {}; the \
                 rest is not timed for singing{credits}",
                self.coverage * 100.0,
                self.syllables,
                format_duration((self.coverage as f64 * duration_ms as f64) as u64)
            ),
        )
    }
}

/// Output of [`assess`]: component scores, shared warnings, measured sync alignment, and content.
#[derive(Debug, Clone, PartialEq)]
pub struct LyricsAssessment {
    /// `lyrics` and `sync` component scores (0–3 each).
    pub breakdown: LyricsBreakdown,
    /// Shared warnings generated during scoring.
    pub warnings: Vec<LyricsWarning>,
    /// Measured syllable-to-note sync alignment (`0.0..=1.0`), when sync was evaluated.
    pub sync_alignment: Option<f32>,
    /// Measured sung content statistics.
    pub content: LyricContent,
}

/// Evaluates `timeline` against `duration_ms` and the target `note_onsets_ms` (e.g. melody channel
/// onsets or all non-drum note onsets).
#[must_use]
pub fn assess(
    timeline: &LyricTimeline,
    duration_ms: u64,
    note_onsets_ms: &[u64],
    thresholds: &SuitabilityThresholds,
) -> LyricsAssessment {
    let mut warnings = Vec::new();
    let mut breakdown = LyricsBreakdown::default();
    let granularity = timeline.granularity();

    let content = LyricContent::measure(timeline, duration_ms);
    let syllable_ms: Vec<u64> = timeline
        .lines
        .iter()
        .flat_map(|l| &l.syllables)
        .map(|s| s.start_us / 1_000)
        .collect();
    let all_at_zero = !syllable_ms.is_empty() && syllable_ms.iter().all(|&t| t == 0);
    let negligible = content.is_negligible(thresholds) && !all_at_zero;
    let chord_chart = content.is_chord_chart(thresholds) && !all_at_zero;
    let brief = content.is_too_brief(thresholds) && !all_at_zero;

    breakdown.lyrics = match granularity {
        LyricGranularity::None => {
            warnings.push(LyricsWarning::new(
                LyricsWarningCode::NoLyrics,
                "no lyrics found; there are no words to sing along to",
            ));
            0
        }
        _ if chord_chart => {
            warnings.push(LyricsWarning::new(
                LyricsWarningCode::ChordNamesOnly,
                format!(
                    "the lyric track holds chord names rather than words ({} of {} lines); there \
                     is nothing to sing along to",
                    content.chord_lines, content.judged_lines
                ),
            ));
            0
        }
        _ if negligible => {
            let (code, message) = content.unsingable(duration_ms, thresholds);
            warnings.push(LyricsWarning::new(code, message));
            0
        }
        _ if brief => {
            warnings.push(LyricsWarning::new(
                LyricsWarningCode::BriefSinging,
                format!(
                    "only {} of singing across {}; there is too little of it to be worth choosing",
                    format_duration(content.sung_ms),
                    format_duration(duration_ms)
                ),
            ));
            0
        }
        LyricGranularity::LineLevel => {
            warnings.push(LyricsWarning::new(
                LyricsWarningCode::LineLevelLyrics,
                "lyrics are timed a line at a time, so the highlight cannot follow the words",
            ));
            1
        }
        LyricGranularity::SyllableLevel if content.is_sparse(thresholds) => {
            warnings.push(LyricsWarning::new(
                LyricsWarningCode::SparseLyrics,
                format!(
                    "only {} syllable(s), covering {:.0}% of the song; thinner than a song usually is",
                    content.syllables,
                    content.coverage * 100.0
                ),
            ));
            2
        }
        LyricGranularity::SyllableLevel if timeline.word_ends.divided() => {
            warnings.push(LyricsWarning::new(
                LyricsWarningCode::NoWordBoundaries,
                "the file spaces every syllable or none of them, so nothing in it says where a \
                 word ends; the words are drawn divided rather than joined",
            ));
            2
        }
        LyricGranularity::SyllableLevel => 3,
    };

    let mut measured_sync = None;
    breakdown.sync = if granularity == LyricGranularity::None || negligible || chord_chart || brief
    {
        0
    } else if all_at_zero {
        warnings.push(LyricsWarning::new(
            LyricsWarningCode::LyricsAllAtZero,
            "every lyric timing point is at the start of the song; the words cannot be followed",
        ));
        0
    } else {
        let alignment = sync_alignment(note_onsets_ms, &syllable_ms, thresholds.sync_window_ms);
        measured_sync = Some(alignment);
        if alignment < thresholds.poor_sync_alignment {
            warnings.push(LyricsWarning::new(
                LyricsWarningCode::PoorLyricSync,
                format!(
                    "only {:.0}% of syllables land near a note; the lyrics may not be timed to \
                     this arrangement",
                    alignment * 100.0
                ),
            ));
        }
        (alignment * 3.0).round().clamp(0.0, 3.0) as u8
    };

    LyricsAssessment {
        breakdown,
        warnings,
        sync_alignment: measured_sync,
        content,
    }
}

/// Whether `text` looks like contact details (email, web URL, or telephone number).
#[must_use]
pub fn is_credit_line(text: &str) -> bool {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return false;
    }
    let lower = trimmed.to_lowercase();
    if let Some((_, after)) = lower.split_once('@')
        && after.contains('.')
        && !after.chars().any(char::is_whitespace)
    {
        return true;
    }
    if lower.contains("http://") || lower.contains("https://") || lower.contains("www.") {
        return true;
    }
    let digits = trimmed.chars().filter(char::is_ascii_digit).count();
    let solid = trimmed.chars().filter(|c| !c.is_whitespace()).count();
    digits >= 7 && solid > 0 && digits * 2 >= solid
}

/// Whether `text` consists exclusively of chord symbols (e.g. `F#m7`, `A7/G`, `A min 7th /G`).
#[must_use]
pub fn is_chord_symbol(text: &str) -> bool {
    let mut roots = 0_usize;
    for word in text.split_whitespace() {
        if let Some(rest) = strip_root(word) {
            if !is_chord_suffix(rest) {
                return false;
            }
            roots += 1;
        } else if !is_chord_suffix(word) {
            return false;
        }
    }
    roots > 0
}

fn strip_root(word: &str) -> Option<&str> {
    let rest = word.strip_prefix(['A', 'B', 'C', 'D', 'E', 'F', 'G'])?;
    Some(rest.strip_prefix(['#', 'b']).unwrap_or(rest))
}

fn is_chord_suffix(text: &str) -> bool {
    const PIECES: [&str; 17] = [
        "maj", "Maj", "MAJ", "min", "Min", "MIN", "dim", "aug", "sus", "add", "th", "M", "m", "+",
        "-", "#", "b",
    ];
    let mut rest = text;
    while !rest.is_empty() {
        if let Some(bass) = rest.strip_prefix('/') {
            return strip_root(bass).is_some_and(str::is_empty);
        }
        if let Some(after) = rest.strip_prefix(|c: char| c.is_ascii_digit()) {
            rest = after;
        } else if let Some(after) = PIECES.iter().find_map(|piece| rest.strip_prefix(piece)) {
            rest = after;
        } else {
            return false;
        }
    }
    true
}

/// Share of `syllable_ms` landing within `window_ms` of any timestamp in `note_onsets_ms`.
#[must_use]
pub fn sync_alignment(note_onsets_ms: &[u64], syllable_ms: &[u64], window_ms: u64) -> f32 {
    if syllable_ms.is_empty() || note_onsets_ms.is_empty() {
        return 0.0;
    }
    let mut onsets = note_onsets_ms.to_vec();
    onsets.sort_unstable();
    onsets.dedup();
    let matched = syllable_ms
        .iter()
        .filter(|&&t| nearest_distance(&onsets, t) <= window_ms)
        .count();
    matched as f32 / syllable_ms.len() as f32
}

fn nearest_distance(sorted: &[u64], target: u64) -> u64 {
    match sorted.binary_search(&target) {
        Ok(_) => 0,
        Err(i) => {
            let after = sorted.get(i).map(|&v| v.abs_diff(target));
            let before = i
                .checked_sub(1)
                .and_then(|i| sorted.get(i))
                .map(|&v| v.abs_diff(target));
            before.into_iter().chain(after).min().unwrap_or(u64::MAX)
        }
    }
}

fn format_duration(ms: u64) -> String {
    format!("{}:{:02}", ms / 60_000, (ms / 1_000) % 60)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::spacing::WordEnds;
    use crate::timeline::{LyricLine, Syllable};

    #[test]
    fn scores_well_synced_full_lyrics_six_out_of_six() {
        let mut lines = Vec::new();
        let mut onsets = Vec::new();
        let mut t_ms = 5_000_u64;
        for _ in 0..20 {
            let mut syllables = Vec::new();
            for w in 0..5 {
                onsets.push(t_ms);
                syllables.push(Syllable {
                    text: if w == 4 { "la".into() } else { "la ".into() },
                    start_us: t_ms * 1_000,
                    end_us: (t_ms + 400) * 1_000,
                });
                t_ms += 600;
            }
            lines.push(LyricLine {
                start_us: syllables[0].start_us,
                end_us: syllables[4].end_us,
                page: 0,
                syllables,
                contact_redacted: false,
            });
        }
        let tl = LyricTimeline {
            lines,
            word_ends: WordEnds::AsWritten,
            lines_are_marked: true,
        };
        let result = assess(&tl, 90_000, &onsets, &SuitabilityThresholds::default());
        assert_eq!(result.breakdown.lyrics, 3);
        assert_eq!(result.breakdown.sync, 3);
        assert!(result.warnings.is_empty());
    }

    #[test]
    fn detects_chord_symbols_and_credit_lines() {
        assert!(is_chord_symbol("F#m7 A7/G Bm"));
        assert!(!is_chord_symbol("A song of love"));
        assert!(is_credit_line("someone@example.com"));
        assert!(!is_credit_line("Hello world"));
    }
}
