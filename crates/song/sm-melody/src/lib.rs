//! Per-channel MIDI statistics and vocal melody channel detection.
//!
//! Pure Rust over note/event inputs and millisecond lyric timing points; independent of any
//! specific MIDI parser, tempo map, or product suitability rubric.

pub mod channel;
pub mod melody;
pub mod thresholds;

pub use channel::{
    ChannelEventKind, ChannelStats, DRUM_CHANNEL, EventInput, NoteInput, measure_events,
    measure_notes,
};
pub use melody::{
    Abstention, MelodyChannel, MelodyEvidence, MelodyLyrics, MelodyOutcome, MelodySignal, detect,
    is_letter_typed, notes_on_the_words, rank,
};
pub use thresholds::MelodyThresholds;
