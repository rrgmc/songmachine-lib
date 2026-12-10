//! Identifying the vocal melody channel, or abstaining when the evidence is insufficient.

#[cfg(feature = "serde")]
use serde::Serialize;

use crate::channel::ChannelStats;
use crate::thresholds::MelodyThresholds;

/// A signal supporting a channel as the vocal melody.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(Serialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "snake_case"))]
pub enum MelodySignal {
    /// A track putting notes on this channel has a melody/vocal name.
    TrackName,
    /// Note onsets align tightly with the sung points.
    LyricAlignment,
    /// Each syllable pairs loosely with a note on this channel (hand-timed lyrics).
    NotePerSyllable,
    /// The channel plays one note at a time.
    Monophonic,
    /// Notes sit within plausible singing range.
    VocalRange,
    /// Conventional melody channel (0-based channel 3 / sheet channel 4).
    ConventionalChannel,
}

/// A confidently identified melody channel.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(Serialize))]
pub struct MelodyChannel {
    /// 0-based MIDI channel.
    pub channel: u8,
    /// Confidence in `0.0..=1.0`, combining separation from the runner-up and own evidence.
    pub confidence: f32,
    /// Signals that fired for this channel.
    pub signals: Vec<MelodySignal>,
    /// Fraction of sung points matched by a note onset on this channel.
    pub lyric_alignment: f32,
    /// Fraction of sounding time with at most one note active.
    pub monophony: f32,
}

/// One channel's standalone melody evidence, whether or not it passed every gate.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(Serialize))]
pub struct MelodyEvidence {
    /// 0-based MIDI channel.
    pub channel: u8,
    /// Strength of this channel's own signals in `0.0..=1.0`.
    pub evidence: f32,
    /// Signals that fired for this channel.
    pub signals: Vec<MelodySignal>,
    /// Fraction of sung points matched by a note onset on this channel.
    pub lyric_alignment: f32,
    /// Fraction of sounding time with at most one note active.
    pub monophony: f32,
    /// Whether the channel passed all gates required by [`detect`].
    pub eligible: bool,
}

/// Why [`detect`] declined to claim a melody channel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(Serialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "snake_case"))]
pub enum Abstention {
    /// No non-drum channel plays any notes.
    NoCandidates,
    /// No channel is sufficiently monophonic.
    NothingMonophonic,
    /// Every monophonic channel sits outside singing range.
    OutsideVocalRange,
    /// Remaining channels do not play while the words are sung.
    SilentUnderTheWords,
    /// No signal beyond monophony ties any channel to the singing.
    NoSupportingEvidence,
    /// Two or more candidates are too close in score to choose safely.
    Ambiguous,
}

/// Outcome of melody detection.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(Serialize))]
#[cfg_attr(feature = "serde", serde(untagged))]
pub enum MelodyOutcome {
    /// A melody channel was confidently identified.
    Found(MelodyChannel),
    /// Detection abstained with a reason.
    Abstained {
        /// Why no channel was claimed.
        abstained: Abstention,
    },
}

impl MelodyOutcome {
    /// The detected channel, if any.
    #[must_use]
    pub fn channel(&self) -> Option<&MelodyChannel> {
        match self {
            Self::Found(melody) => Some(melody),
            Self::Abstained { .. } => None,
        }
    }

    /// Whether a channel was claimed.
    #[must_use]
    pub fn is_found(&self) -> bool {
        matches!(self, Self::Found(_))
    }
}

/// Lyric timing view required by melody detection.
#[derive(Debug, Clone, Copy, Default)]
pub struct MelodyLyrics<'a> {
    /// Every syllable start timestamp in milliseconds.
    pub syllable_ms: &'a [u32],
    /// Every line start timestamp in milliseconds.
    pub line_start_ms: &'a [u32],
    /// Whether the lyrics are typed one Latin letter per event (see [`is_letter_typed`]).
    pub letter_typed: bool,
}

impl<'a> MelodyLyrics<'a> {
    fn sung_points_ms(&self) -> &'a [u32] {
        if self.letter_typed {
            self.line_start_ms
        } else {
            self.syllable_ms
        }
    }
}

/// Determines whether lyrics with file-placed line breaks are typed one Latin letter per event.
#[must_use]
pub fn is_letter_typed<'a>(
    lines_are_marked: bool,
    line_count: usize,
    syllable_texts: impl IntoIterator<Item = &'a str>,
    thresholds: &MelodyThresholds,
) -> bool {
    if !lines_are_marked || line_count < thresholds.letter_typed_min_lines {
        return false;
    }
    let (mut judged, mut letters) = (0_usize, 0_usize);
    for text in syllable_texts {
        let mut chars = text.trim().chars();
        let Some(first) = chars.next() else {
            continue;
        };
        judged += 1;
        if chars.next().is_none() && u32::from(first) < 0x0250 {
            letters += 1;
        }
    }
    judged >= thresholds.letter_typed_min_syllables
        && letters as f32 >= judged as f32 * thresholds.letter_typed_share
}

const MELODY_NAMES: [&str; 15] = [
    "melody",
    "melodia",
    "melodie",
    "vocal",
    "voice",
    "voz",
    "lead",
    "sing",
    "guide",
    "tune",
    "canto",
    "cantor",
    "gesang",
    "tema",
    "principal",
];

struct Candidate {
    channel: u8,
    score: f32,
    signals: Vec<MelodySignal>,
    lyric_alignment: f32,
    monophony: f32,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Voices {
    Single,
    Doubled,
}

/// Attempts to identify the vocal melody channel, abstaining if evidence is weak or ambiguous.
#[must_use]
pub fn detect(
    channels: &[ChannelStats],
    lyrics: &MelodyLyrics<'_>,
    thresholds: &MelodyThresholds,
) -> MelodyOutcome {
    let with_doubled = decide(channels, lyrics, thresholds, Voices::Doubled);
    if with_doubled.is_found() {
        return with_doubled;
    }
    decide(channels, lyrics, thresholds, Voices::Single)
}

fn decide(
    channels: &[ChannelStats],
    lyrics: &MelodyLyrics<'_>,
    thresholds: &MelodyThresholds,
    voices: Voices,
) -> MelodyOutcome {
    let eligible: Vec<&ChannelStats> = channels
        .iter()
        .filter(|stats| !stats.is_drums() && stats.note_count > 0)
        .collect();

    if eligible.is_empty() {
        return MelodyOutcome::Abstained {
            abstained: Abstention::NoCandidates,
        };
    }

    let sung_ms = lyrics.sung_points_ms();

    let monophonic: Vec<&ChannelStats> = eligible
        .iter()
        .copied()
        .filter(|stats| match voices {
            Voices::Single => stats.monophony >= thresholds.melody_min_monophony,
            Voices::Doubled => plays_one_line(lyrics, stats, sung_ms, thresholds),
        })
        .collect();

    if monophonic.is_empty() {
        return MelodyOutcome::Abstained {
            abstained: Abstention::NothingMonophonic,
        };
    }

    let singable: Vec<&ChannelStats> = monophonic
        .iter()
        .copied()
        .filter(|stats| thresholds.is_vocal_range(stats.median_key, stats.vocal_key_fraction))
        .collect();

    if singable.is_empty() {
        return MelodyOutcome::Abstained {
            abstained: Abstention::OutsideVocalRange,
        };
    }

    let present: Vec<&ChannelStats> = singable
        .iter()
        .copied()
        .filter(|stats| plays_under_the_words(stats, lyrics.syllable_ms, thresholds))
        .collect();

    if present.is_empty() {
        return MelodyOutcome::Abstained {
            abstained: Abstention::SilentUnderTheWords,
        };
    }

    let mut candidates: Vec<Candidate> = present
        .iter()
        .map(|stats| score(lyrics, stats, sung_ms, thresholds))
        .collect();

    candidates.retain(is_tied_to_the_singing);

    if candidates.is_empty() {
        return MelodyOutcome::Abstained {
            abstained: Abstention::NoSupportingEvidence,
        };
    }

    candidates.sort_by(|a, b| b.score.total_cmp(&a.score));
    let best = &candidates[0];

    if let Some(runner_up) = candidates.get(1) {
        let beaten =
            runner_up.score <= 0.0 || best.score >= runner_up.score * thresholds.melody_margin;
        if !beaten {
            return MelodyOutcome::Abstained {
                abstained: Abstention::Ambiguous,
            };
        }
    }

    MelodyOutcome::Found(MelodyChannel {
        channel: best.channel,
        confidence: confidence(best, &candidates),
        signals: best.signals.clone(),
        lyric_alignment: best.lyric_alignment,
        monophony: best.monophony,
    })
}

/// Ranks every non-drum sounding channel by standalone melody evidence, strongest first.
#[must_use]
pub fn rank(
    channels: &[ChannelStats],
    lyrics: &MelodyLyrics<'_>,
    thresholds: &MelodyThresholds,
) -> Vec<MelodyEvidence> {
    let sung_ms = lyrics.sung_points_ms();

    let mut ranked: Vec<MelodyEvidence> = channels
        .iter()
        .filter(|stats| !stats.is_drums() && stats.note_count > 0)
        .map(|stats| {
            let candidate = score(lyrics, stats, sung_ms, thresholds);
            let gated = plays_one_line(lyrics, stats, sung_ms, thresholds)
                && thresholds.is_vocal_range(stats.median_key, stats.vocal_key_fraction)
                && plays_under_the_words(stats, lyrics.syllable_ms, thresholds)
                && is_tied_to_the_singing(&candidate);
            MelodyEvidence {
                channel: candidate.channel,
                evidence: evidence_of(candidate.score),
                signals: candidate.signals,
                lyric_alignment: candidate.lyric_alignment,
                monophony: candidate.monophony,
                eligible: gated,
            }
        })
        .collect();
    ranked.sort_by(|a, b| {
        b.evidence
            .total_cmp(&a.evidence)
            .then(a.channel.cmp(&b.channel))
    });
    ranked
}

fn score(
    lyrics: &MelodyLyrics<'_>,
    stats: &ChannelStats,
    sung_ms: &[u32],
    thresholds: &MelodyThresholds,
) -> Candidate {
    let mut signals = Vec::new();
    let mut score = 0.0_f32;

    let alignment = lyric_alignment(stats, sung_ms, thresholds);
    if alignment > 0.0 {
        score += 4.0 * alignment;
        if alignment >= thresholds.melody_min_lyric_alignment {
            signals.push(MelodySignal::LyricAlignment);
        }
    }

    if alignment < thresholds.melody_min_lyric_alignment
        && has_a_note_for_each_syllable(lyrics, stats, thresholds)
    {
        score += 2.0;
        signals.push(MelodySignal::NotePerSyllable);
    }

    if stats.track_names.iter().any(|name| is_melody_name(name)) {
        score += 3.0;
        signals.push(MelodySignal::TrackName);
    }

    score += stats.monophony;
    signals.push(MelodySignal::Monophonic);
    signals.push(MelodySignal::VocalRange);

    if stats.channel == thresholds.conventional_melody_channel {
        score += 0.5;
        signals.push(MelodySignal::ConventionalChannel);
    }

    Candidate {
        channel: stats.channel,
        score,
        signals,
        lyric_alignment: alignment,
        monophony: stats.monophony,
    }
}

fn is_tied_to_the_singing(candidate: &Candidate) -> bool {
    candidate.signals.iter().any(|signal| {
        matches!(
            signal,
            MelodySignal::LyricAlignment | MelodySignal::TrackName | MelodySignal::NotePerSyllable
        )
    })
}

fn has_a_note_for_each_syllable(
    lyrics: &MelodyLyrics<'_>,
    stats: &ChannelStats,
    thresholds: &MelodyThresholds,
) -> bool {
    if lyrics.letter_typed {
        return false;
    }
    let window = thresholds.note_pairing_window_ms;
    syllables_within(stats, lyrics.syllable_ms, window) >= thresholds.melody_min_note_pairing
        && notes_within(stats, lyrics.syllable_ms, window) >= thresholds.melody_min_note_pairing
}

fn plays_one_line(
    lyrics: &MelodyLyrics<'_>,
    stats: &ChannelStats,
    sung_ms: &[u32],
    thresholds: &MelodyThresholds,
) -> bool {
    stats.monophony >= thresholds.melody_min_monophony
        || (stats.monophony >= thresholds.melody_min_monophony_aligned
            && lyric_alignment(stats, sung_ms, thresholds) >= thresholds.melody_min_lyric_alignment
            && notes_on_the_words(lyrics, stats, thresholds)
                >= thresholds.melody_min_notes_on_words)
}

fn lyric_alignment(stats: &ChannelStats, sung_ms: &[u32], thresholds: &MelodyThresholds) -> f32 {
    syllables_within(stats, sung_ms, thresholds.note_align_window_ms)
}

fn plays_under_the_words(
    stats: &ChannelStats,
    syllable_ms: &[u32],
    thresholds: &MelodyThresholds,
) -> bool {
    syllable_ms.is_empty()
        || syllables_within(stats, syllable_ms, thresholds.melody_presence_window_ms)
            >= thresholds.melody_min_lyric_presence
}

/// Fraction of a channel's notes during the lyric span that start on a syllable within
/// [`MelodyThresholds::note_align_window_ms`].
#[must_use]
pub fn notes_on_the_words(
    lyrics: &MelodyLyrics<'_>,
    stats: &ChannelStats,
    thresholds: &MelodyThresholds,
) -> f32 {
    notes_within(stats, lyrics.syllable_ms, thresholds.note_align_window_ms)
}

fn notes_within(stats: &ChannelStats, points_ms: &[u32], window: u32) -> f32 {
    let (Some(&first), Some(&last)) = (points_ms.iter().min(), points_ms.iter().max()) else {
        return 0.0;
    };
    let mut sorted = points_ms.to_vec();
    sorted.sort_unstable();
    let (mut played, mut matched) = (0_usize, 0_usize);
    for &onset in &stats.onset_ms {
        if onset.saturating_add(window) < first || onset > last.saturating_add(window) {
            continue;
        }
        played += 1;
        if nearest_distance(&sorted, onset) <= window {
            matched += 1;
        }
    }
    if played == 0 {
        0.0
    } else {
        matched as f32 / played as f32
    }
}

fn syllables_within(stats: &ChannelStats, syllable_ms: &[u32], window: u32) -> f32 {
    if syllable_ms.is_empty() || stats.onset_ms.is_empty() {
        return 0.0;
    }
    let matched = syllable_ms
        .iter()
        .filter(|&&target| nearest_distance(&stats.onset_ms, target) <= window)
        .count();
    matched as f32 / syllable_ms.len() as f32
}

/// Distance from `target` to the nearest value in a sorted slice (`u32::MAX` if empty).
#[must_use]
pub fn nearest_distance(sorted: &[u32], target: u32) -> u32 {
    match sorted.binary_search(&target) {
        Ok(_) => 0,
        Err(index) => {
            let after = sorted.get(index).map(|&v| v.abs_diff(target));
            let before = index
                .checked_sub(1)
                .and_then(|i| sorted.get(i))
                .map(|&v| v.abs_diff(target));
            match (before, after) {
                (Some(a), Some(b)) => a.min(b),
                (Some(a), None) => a,
                (None, Some(b)) => b,
                (None, None) => u32::MAX,
            }
        }
    }
}

fn is_melody_name(name: &str) -> bool {
    let lower = name.trim().to_lowercase();
    MELODY_NAMES
        .iter()
        .any(|candidate| lower.contains(candidate))
}

fn confidence(best: &Candidate, all: &[Candidate]) -> f32 {
    let runner_up = all.get(1).map_or(0.0, |c| c.score);
    let separation = if best.score > 0.0 {
        (best.score - runner_up) / best.score
    } else {
        0.0
    };
    ((separation * 0.5) + (evidence_of(best.score) * 0.5)).clamp(0.0, 1.0)
}

fn evidence_of(score: f32) -> f32 {
    (score / 8.0).clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::channel::{NoteInput, measure_notes};

    #[test]
    fn identifies_aligned_monophonic_vocal_melody() {
        let mut notes = Vec::new();
        let mut syllable_ms = Vec::new();
        for i in 0..32_u64 {
            let start_ms = i * 500;
            syllable_ms.push(start_ms as u32);
            // Channel 3: melody aligned with syllables.
            notes.push(NoteInput {
                channel: 3,
                key: 64,
                start_us: start_ms * 1_000,
                end_us: (start_ms + 400) * 1_000,
                track: 0,
                drums: false,
            });
            // Channel 1: polyphonic piano chords.
            for key in [48, 52, 55] {
                notes.push(NoteInput {
                    channel: 1,
                    key,
                    start_us: start_ms * 1_000,
                    end_us: (start_ms + 450) * 1_000,
                    track: 1,
                    drums: false,
                });
            }
        }

        let names = [Some("Melody".to_owned()), Some("Piano".to_owned())];
        let thresholds = MelodyThresholds::default();
        let stats = measure_notes(&notes, &names, &thresholds);
        let lyrics = MelodyLyrics {
            syllable_ms: &syllable_ms,
            line_start_ms: &[0, 4_000, 8_000, 12_000],
            letter_typed: false,
        };

        let outcome = detect(&stats, &lyrics, &thresholds);
        let found = outcome.channel().expect("melody found");
        assert_eq!(found.channel, 3);
        assert!(found.signals.contains(&MelodySignal::LyricAlignment));
        assert!(found.signals.contains(&MelodySignal::TrackName));

        let ranked = rank(&stats, &lyrics, &thresholds);
        assert_eq!(ranked[0].channel, 3);
        assert!(ranked[0].eligible);
        assert!(!ranked[1].eligible);
    }

    #[test]
    fn abstains_on_ambiguous_twin_melodies() {
        let mut notes = Vec::new();
        let mut syllable_ms = Vec::new();
        for i in 0..16_u64 {
            let start_ms = i * 500;
            syllable_ms.push(start_ms as u32);
            for ch in [0, 1] {
                notes.push(NoteInput {
                    channel: ch,
                    key: 65,
                    start_us: start_ms * 1_000,
                    end_us: (start_ms + 400) * 1_000,
                    track: u16::from(ch),
                    drums: false,
                });
            }
        }
        let names = [Some("Voice 1".to_owned()), Some("Voice 2".to_owned())];
        let thresholds = MelodyThresholds::default();
        let stats = measure_notes(&notes, &names, &thresholds);
        let lyrics = MelodyLyrics {
            syllable_ms: &syllable_ms,
            line_start_ms: &[0, 4_000],
            letter_typed: false,
        };
        assert_eq!(
            detect(&stats, &lyrics, &thresholds),
            MelodyOutcome::Abstained {
                abstained: Abstention::Ambiguous
            }
        );
    }
}
