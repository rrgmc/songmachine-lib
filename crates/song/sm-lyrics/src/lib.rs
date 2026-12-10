//! Shared lyric encoding detection, clean-ups, microsecond timeline building, MIDI extraction,
//! and lyrics suitability scoring.
//!
//! All timestamps in [`LyricTimeline`], [`LyricLine`], [`Syllable`], and [`ChordMark`] are in
//! `u64` microseconds from the start of the song.

pub mod annotations;
pub mod encoding;
pub mod fold;
pub mod midi;
pub mod notices;
pub mod recase;
pub mod redact;
pub mod spacing;
pub mod suitability;
pub mod timeline;

pub use annotations::{ChordMark, Dialect};
pub use encoding::{EncodingSource, TextDecoder, decode_text_file, is_known_label};
pub use fold::{FOLD_REVISION, fold};
pub use midi::{
    KaraokeFlavor, LyricsHints, MidiLyrics, MidiLyricsOptions, detect_midi_encoding,
    extract_midi_lyrics,
};
pub use spacing::{SYLLABLE_DIVIDER, SpaceMark, WordEnds};
pub use suitability::{
    LYRICS_COMPONENT_MAX, LyricContent, LyricsAssessment, LyricsBreakdown, LyricsWarning,
    LyricsWarningCode, SuitabilityThresholds,
};
pub use timeline::{
    BuildOptions, LineBreak, LyricGranularity, LyricLine, LyricTimeline, RawSyllable, Syllable,
    build_timeline,
};
