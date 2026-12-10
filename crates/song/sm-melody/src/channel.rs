//! Per-channel measurements from paired notes or unpaired MIDI events.

#[cfg(feature = "serde")]
use serde::Serialize;

use crate::thresholds::MelodyThresholds;

/// Standard General MIDI drum channel (0-based channel 9, sheet channel 10).
pub const DRUM_CHANNEL: u8 = 9;

/// Measured statistics for one sounding MIDI channel.
#[derive(Debug, Clone, Default, PartialEq)]
#[cfg_attr(feature = "serde", derive(Serialize))]
pub struct ChannelStats {
    /// 0-based MIDI channel (0–15).
    pub channel: u8,
    /// Whether this channel is a drum part.
    pub drums: bool,
    /// Number of note onsets.
    pub note_count: u32,
    /// Note-on timestamps in milliseconds, ascending.
    pub onset_ms: Vec<u32>,
    /// Lowest MIDI key played.
    pub min_key: u8,
    /// Highest MIDI key played.
    pub max_key: u8,
    /// Median MIDI key played.
    pub median_key: u8,
    /// Fraction of notes within the configured vocal key range.
    pub vocal_key_fraction: f32,
    /// Fraction of sounding time with at most one note active (`0.0..=1.0`).
    pub monophony: f32,
    /// Total microseconds with at least one note sounding.
    pub sounding_us: u64,
    /// Track names of tracks that placed notes on this channel.
    pub track_names: Vec<String>,
    /// General MIDI programs selected on this channel in first-seen order (populated by
    /// [`measure_events`]).
    pub programs: Vec<u8>,
}

impl ChannelStats {
    /// Whether this channel is a drum part.
    #[must_use]
    pub fn is_drums(&self) -> bool {
        self.drums
    }
}

/// One paired note input for [`measure_notes`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NoteInput {
    /// 0-based MIDI channel (0–15).
    pub channel: u8,
    /// MIDI key (0–127).
    pub key: u8,
    /// Note start timestamp in microseconds.
    pub start_us: u64,
    /// Note end timestamp in microseconds.
    pub end_us: u64,
    /// Source track index.
    pub track: u16,
    /// Whether this note belongs to a drum part.
    pub drums: bool,
}

/// Event kind for [`measure_events`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChannelEventKind {
    /// Note-on with velocity > 0.
    NoteOn {
        /// MIDI key (0–127).
        key: u8,
    },
    /// Note-off (or note-on with velocity 0).
    NoteOff,
    /// Program change (0–127).
    ProgramChange {
        /// General MIDI program number.
        program: u8,
    },
}

/// One unpaired event input for [`measure_events`], sorted by `time_us`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EventInput {
    /// Event timestamp in microseconds.
    pub time_us: u64,
    /// 0-based MIDI channel (0–15).
    pub channel: u8,
    /// Source track index.
    pub track: u16,
    /// Event kind.
    pub kind: ChannelEventKind,
}

/// Measures every sounding channel from paired notes (expected sorted by `start_us`), ordered by
/// channel number.
#[must_use]
pub fn measure_notes(
    notes: &[NoteInput],
    track_names: &[Option<String>],
    thresholds: &MelodyThresholds,
) -> Vec<ChannelStats> {
    (0..16_u8)
        .filter_map(|channel| measure_one_notes(notes, track_names, thresholds, channel))
        .collect()
}

fn measure_one_notes(
    all_notes: &[NoteInput],
    track_names: &[Option<String>],
    thresholds: &MelodyThresholds,
    channel: u8,
) -> Option<ChannelStats> {
    let notes: Vec<&NoteInput> = all_notes.iter().filter(|n| n.channel == channel).collect();
    if notes.is_empty() {
        return None;
    }

    let mut keys: Vec<u8> = notes.iter().map(|n| n.key).collect();
    keys.sort_unstable();
    let median_key = keys[keys.len() / 2];
    let in_range = keys
        .iter()
        .filter(|&&key| (thresholds.vocal_key_min..=thresholds.vocal_key_max).contains(&key))
        .count();
    let vocal_key_fraction = in_range as f32 / keys.len() as f32;

    let mut edges: Vec<(u64, i32)> = notes
        .iter()
        .flat_map(|n| [(n.start_us, 1), (n.end_us, -1)])
        .collect();
    edges.sort_unstable();
    let (mut active, mut last, mut sounding_us, mut polyphonic_us) = (0_i32, 0_u64, 0_u64, 0_u64);
    for (time, step) in edges {
        let span = time.saturating_sub(last);
        if active >= 1 {
            sounding_us += span;
        }
        if active >= 2 {
            polyphonic_us += span;
        }
        last = time;
        active = (active + step).max(0);
    }
    let monophony = if sounding_us == 0 {
        0.0
    } else {
        1.0 - (polyphonic_us as f32 / sounding_us as f32)
    };

    let mut tracks: Vec<u16> = notes.iter().map(|n| n.track).collect();
    tracks.sort_unstable();
    tracks.dedup();
    let names = tracks
        .iter()
        .filter_map(|&track| track_names.get(usize::from(track)).cloned().flatten())
        .collect();

    let mut onset_ms: Vec<u32> = notes.iter().map(|n| us_to_ms(n.start_us)).collect();
    onset_ms.sort_unstable();

    Some(ChannelStats {
        channel,
        drums: notes[0].drums,
        note_count: u32::try_from(notes.len()).unwrap_or(u32::MAX),
        onset_ms,
        min_key: keys[0],
        max_key: keys[keys.len() - 1],
        median_key,
        vocal_key_fraction,
        monophony: monophony.clamp(0.0, 1.0),
        sounding_us,
        track_names: names,
        programs: Vec::new(),
    })
}

/// Measures every sounding channel in a single pass over time-ordered unpaired events, ordered by
/// channel number.
///
/// Notes still sounding at the end of the event stream are held until `duration_us`.
#[must_use]
pub fn measure_events(
    events: &[EventInput],
    duration_us: u64,
    drum_channels: u16,
    track_names: &[Option<String>],
    thresholds: &MelodyThresholds,
) -> Vec<ChannelStats> {
    let mut per_channel: Vec<ChannelBuilder> = (0..16_u8).map(ChannelBuilder::new).collect();

    for event in events {
        let Some(builder) = per_channel.get_mut(usize::from(event.channel)) else {
            continue;
        };
        match event.kind {
            ChannelEventKind::NoteOn { key } => builder.note_on(event.time_us, key, event.track),
            ChannelEventKind::NoteOff => builder.note_off(event.time_us),
            ChannelEventKind::ProgramChange { program } => builder.program(program),
        }
    }

    per_channel
        .into_iter()
        .filter_map(|builder| builder.finish(duration_us, drum_channels, track_names, thresholds))
        .collect()
}

struct ChannelBuilder {
    channel: u8,
    keys: Vec<u8>,
    onset_ms: Vec<u32>,
    programs: Vec<u8>,
    tracks: Vec<u16>,
    active: u32,
    last_us: u64,
    sounding_us: u64,
    polyphonic_us: u64,
}

impl ChannelBuilder {
    fn new(channel: u8) -> Self {
        Self {
            channel,
            keys: Vec::new(),
            onset_ms: Vec::new(),
            programs: Vec::new(),
            tracks: Vec::new(),
            active: 0,
            last_us: 0,
            sounding_us: 0,
            polyphonic_us: 0,
        }
    }

    fn advance(&mut self, time_us: u64) {
        let span = time_us.saturating_sub(self.last_us);
        if self.active >= 1 {
            self.sounding_us += span;
        }
        if self.active >= 2 {
            self.polyphonic_us += span;
        }
        self.last_us = time_us;
    }

    fn note_on(&mut self, time_us: u64, key: u8, track: u16) {
        self.advance(time_us);
        self.active += 1;
        self.keys.push(key);
        self.onset_ms.push(us_to_ms(time_us));
        if !self.tracks.contains(&track) {
            self.tracks.push(track);
        }
    }

    fn note_off(&mut self, time_us: u64) {
        self.advance(time_us);
        self.active = self.active.saturating_sub(1);
    }

    fn program(&mut self, program: u8) {
        if !self.programs.contains(&program) {
            self.programs.push(program);
        }
    }

    fn finish(
        mut self,
        duration_us: u64,
        drum_channels: u16,
        track_names: &[Option<String>],
        thresholds: &MelodyThresholds,
    ) -> Option<ChannelStats> {
        if self.keys.is_empty() {
            return None;
        }
        self.advance(duration_us);

        let mut sorted = self.keys;
        sorted.sort_unstable();
        let median_key = sorted[sorted.len() / 2];
        let in_range = sorted
            .iter()
            .filter(|&&key| (thresholds.vocal_key_min..=thresholds.vocal_key_max).contains(&key))
            .count();
        let vocal_key_fraction = in_range as f32 / sorted.len() as f32;

        let monophony = if self.sounding_us == 0 {
            0.0
        } else {
            1.0 - (self.polyphonic_us as f32 / self.sounding_us as f32)
        };

        let names = self
            .tracks
            .iter()
            .filter_map(|&track| track_names.get(usize::from(track)).cloned().flatten())
            .collect();

        Some(ChannelStats {
            channel: self.channel,
            drums: (drum_channels & (1_u16 << self.channel)) != 0,
            note_count: u32::try_from(sorted.len()).unwrap_or(u32::MAX),
            onset_ms: self.onset_ms,
            min_key: sorted[0],
            max_key: sorted[sorted.len() - 1],
            median_key,
            vocal_key_fraction,
            monophony: monophony.clamp(0.0, 1.0),
            sounding_us: self.sounding_us,
            track_names: names,
            programs: self.programs,
        })
    }
}

/// Converts microseconds to whole milliseconds, clamping at `u32::MAX`.
#[must_use]
pub fn us_to_ms(us: u64) -> u32 {
    u32::try_from(us / 1_000).unwrap_or(u32::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notes_and_events_agree_on_monophonic_and_chord_channels() {
        let notes: Vec<NoteInput> = (0..8)
            .map(|i| NoteInput {
                channel: 0,
                key: 60 + i,
                start_us: u64::from(i) * 500_000,
                end_us: u64::from(i) * 500_000 + 400_000,
                track: 0,
                drums: false,
            })
            .collect();
        let names = [Some("Melody".to_owned())];
        let stats_notes = measure_notes(&notes, &names, &MelodyThresholds::default());
        assert_eq!(stats_notes.len(), 1);
        assert!((stats_notes[0].monophony - 1.0).abs() < 1e-6);
        assert_eq!(stats_notes[0].track_names, ["Melody"]);

        let mut events = Vec::new();
        events.push(EventInput {
            time_us: 0,
            channel: 0,
            track: 0,
            kind: ChannelEventKind::ProgramChange { program: 73 },
        });
        for n in &notes {
            events.push(EventInput {
                time_us: n.start_us,
                channel: n.channel,
                track: n.track,
                kind: ChannelEventKind::NoteOn { key: n.key },
            });
            events.push(EventInput {
                time_us: n.end_us,
                channel: n.channel,
                track: n.track,
                kind: ChannelEventKind::NoteOff,
            });
        }
        let stats_events = measure_events(
            &events,
            4_000_000,
            1 << DRUM_CHANNEL,
            &names,
            &MelodyThresholds::default(),
        );
        assert_eq!(stats_events.len(), 1);
        assert!((stats_events[0].monophony - 1.0).abs() < 1e-6);
        assert_eq!(stats_events[0].programs, [73]);
        assert_eq!(stats_events[0].onset_ms, stats_notes[0].onset_ms);
    }
}
