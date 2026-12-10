//! Thresholds for channel measurement and vocal melody detection.

/// Thresholds controlling [`crate::channel`] measurement and [`crate::melody`] detection.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MelodyThresholds {
    /// Minimum monophony for a single-voice melody candidate.
    pub melody_min_monophony: f32,
    /// Lower monophony floor for a doubled vocal line that aligns strongly with the words.
    pub melody_min_monophony_aligned: f32,
    /// Minimum fraction of channel notes under the words that start on a syllable (for doubled lines).
    pub melody_min_notes_on_words: f32,
    /// Minimum lyric alignment fraction to emit [`crate::MelodySignal::LyricAlignment`].
    pub melody_min_lyric_alignment: f32,
    /// Required score ratio between the winner and the runner-up before claiming a channel.
    pub melody_margin: f32,
    /// Alignment window in milliseconds between a note onset and a syllable start.
    pub note_align_window_ms: u32,
    /// Looser pairing window in milliseconds for hand-timed lyrics (`NotePerSyllable`).
    pub note_pairing_window_ms: u32,
    /// Minimum bidirectional pairing ratio for [`crate::MelodySignal::NotePerSyllable`].
    pub melody_min_note_pairing: f32,
    /// Presence window in milliseconds to confirm a channel plays while words are sung.
    pub melody_presence_window_ms: u32,
    /// Minimum fraction of syllables with a nearby note to pass presence gating.
    pub melody_min_lyric_presence: f32,
    /// 0-based conventional melody channel (MIDI channel 4 = 3).
    pub conventional_melody_channel: u8,
    /// Share of single-character Latin syllables that classifies lyrics as letter-typed.
    pub letter_typed_share: f32,
    /// Minimum judged syllables required for letter-typed classification.
    pub letter_typed_min_syllables: usize,
    /// Minimum marked lines required for letter-typed classification.
    pub letter_typed_min_lines: usize,
    /// Lowest MIDI key inside plausible singing range (G2).
    pub vocal_key_min: u8,
    /// Highest MIDI key inside plausible singing range (C6).
    pub vocal_key_max: u8,
    /// Lowest median MIDI key for a vocal melody (G3).
    pub vocal_median_min: u8,
    /// Highest median MIDI key for a vocal melody (G5).
    pub vocal_median_max: u8,
    /// Minimum fraction of notes inside `vocal_key_min..=vocal_key_max`.
    pub melody_min_vocal_fraction: f32,
}

impl Default for MelodyThresholds {
    fn default() -> Self {
        Self {
            melody_min_monophony: 0.90,
            melody_min_monophony_aligned: 0.60,
            melody_min_notes_on_words: 0.70,
            melody_min_lyric_alignment: 0.70,
            melody_margin: 1.5,
            note_align_window_ms: 60,
            note_pairing_window_ms: 250,
            melody_min_note_pairing: 0.90,
            melody_presence_window_ms: 1_000,
            melody_min_lyric_presence: 0.5,
            conventional_melody_channel: 3,
            letter_typed_share: 0.90,
            letter_typed_min_syllables: 32,
            letter_typed_min_lines: 8,
            vocal_key_min: 43,
            vocal_key_max: 84,
            vocal_median_min: 55,
            vocal_median_max: 79,
            melody_min_vocal_fraction: 0.90,
        }
    }
}

impl MelodyThresholds {
    /// Whether a channel's median key and in-range fraction sit within plausible singing range.
    #[must_use]
    pub fn is_vocal_range(&self, median_key: u8, vocal_key_fraction: f32) -> bool {
        (self.vocal_median_min..=self.vocal_median_max).contains(&median_key)
            && vocal_key_fraction >= self.melody_min_vocal_fraction
    }
}
