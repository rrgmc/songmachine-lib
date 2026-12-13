//! Detecting and recentering pitch bends left off center after a return gesture stops short.

use crate::{
    BEND_CENTER, CC_RESET_ALL_CONTROLLERS, CHANNELS, Fix, FixEvent, FixEventKind, is_drums,
};

/// Minimum pitch offset in cents before the detector proposes a recenter fix.
pub const MIN_CENTS: f32 = 20.0;

/// Minimum number of distinct stranded note onsets on a channel before proposing a fix.
pub const MIN_ONSETS: usize = 2;

const CC_DATA_COARSE: u8 = 6;
const CC_DATA_FINE: u8 = 38;
const CC_NRPN_LSB: u8 = 98;
const CC_NRPN_MSB: u8 = 99;
const CC_RPN_LSB: u8 = 100;
const CC_RPN_MSB: u8 = 101;

/// Whether a note starting at `note_time` plays on a bend left behind at least `wait_gap` earlier.
#[must_use]
pub fn is_stranded(note_time: u64, bend: u16, last_bend_time: Option<u64>, wait_gap: u64) -> bool {
    stranded_from(bend, last_bend_time, wait_gap).is_some_and(|from| note_time >= from)
}

/// Earliest timestamp at which a note would count as stranded on `bend`, or `None` if centered or
/// no bend has been sent yet.
#[must_use]
pub fn stranded_from(bend: u16, last_bend_time: Option<u64>, wait_gap: u64) -> Option<u64> {
    if bend == BEND_CENTER {
        None
    } else {
        last_bend_time.map(|time| time.saturating_add(wait_gap))
    }
}

fn distance(bend: u16) -> u16 {
    bend.abs_diff(BEND_CENTER)
}

#[derive(Clone, Copy)]
struct ChannelState {
    bend: u16,
    last_bend_time: Option<u64>,
    /// The bend that sounded before the timestamp of `last_bend_time`.
    sounded: u16,
    /// Whether the bends at `last_bend_time` continue the gesture before them.
    continues: bool,
    peak: u16,
    ended_return: bool,
    rpn: (u8, u8),
    registered_selected: bool,
    range_coarse: u8,
    range_fine: u8,
    last_onset: Option<u64>,
}

impl Default for ChannelState {
    fn default() -> Self {
        Self {
            bend: BEND_CENTER,
            last_bend_time: None,
            sounded: BEND_CENTER,
            continues: false,
            peak: 0,
            ended_return: false,
            rpn: (0x7F, 0x7F),
            registered_selected: false,
            range_coarse: 2,
            range_fine: 0,
            last_onset: None,
        }
    }
}

impl ChannelState {
    fn offset_cents(&self) -> f32 {
        let range = f32::from(self.range_coarse) * 100.0 + f32::from(self.range_fine);
        (f32::from(self.bend) - f32::from(BEND_CENTER)).abs() / f32::from(BEND_CENTER) * range
    }
}

/// One note onset that started on a stranded pitch bend.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Stranded {
    /// 0-based MIDI channel.
    pub channel: u8,
    /// Note onset timestamp in the caller's time unit.
    pub time: u64,
    /// 14-bit bend value active at the onset.
    pub bend: u16,
    /// Offset in cents under the channel's pitch bend sensitivity.
    pub cents: f32,
    /// Timestamp of the channel's last pitch bend event.
    pub last_bend_time: u64,
}

/// Counts distinct stranded note onsets per channel of at least `min_cents`.
#[must_use]
pub fn stranded_onsets(
    events: &[FixEvent],
    drum_channels: u16,
    wait_gap: u64,
    min_cents: f32,
) -> [usize; CHANNELS] {
    let mut counts = [0usize; CHANNELS];
    for onset in stranded(events, drum_channels, wait_gap, min_cents) {
        counts[usize::from(onset.channel)] += 1;
    }
    counts
}

/// Lists every distinct stranded note onset of at least `min_cents` in event order.
#[must_use]
pub fn stranded(
    events: &[FixEvent],
    drum_channels: u16,
    wait_gap: u64,
    min_cents: f32,
) -> Vec<Stranded> {
    let mut channels = [ChannelState::default(); CHANNELS];
    let mut found = Vec::new();

    for event in events {
        let Some(state) = channels.get_mut(usize::from(event.channel)) else {
            continue;
        };
        match event.kind {
            FixEventKind::PitchBend { value } => {
                // Bends sharing a timestamp have no order anybody hears: only the last one sounds,
                // and a file written on a coarse grid can hold a whole return in one, shuffled. So
                // a bend at the timestamp of the one before it takes that one's place, measured
                // against what sounded before the timestamp.
                if state.last_bend_time != Some(event.time) {
                    state.continues = state
                        .last_bend_time
                        .is_some_and(|time| event.time.saturating_sub(time) <= wait_gap);
                    state.peak = if state.continues {
                        state.peak.max(distance(state.bend))
                    } else {
                        0
                    };
                    state.sounded = state.bend;
                }
                state.ended_return = state.continues
                    && distance(value) < distance(state.sounded)
                    && distance(value).saturating_mul(2) <= state.peak;
                state.bend = value;
                state.last_bend_time = Some(event.time);
            }
            FixEventKind::Controller { controller, value } => match controller {
                CC_RESET_ALL_CONTROLLERS => {
                    state.bend = BEND_CENTER;
                    state.ended_return = false;
                }
                CC_RPN_MSB => {
                    state.rpn.0 = value;
                    state.registered_selected = true;
                }
                CC_RPN_LSB => {
                    state.rpn.1 = value;
                    state.registered_selected = true;
                }
                CC_NRPN_MSB | CC_NRPN_LSB => state.registered_selected = false,
                CC_DATA_COARSE if state.registered_selected && state.rpn == (0, 0) => {
                    state.range_coarse = value;
                }
                CC_DATA_FINE if state.registered_selected && state.rpn == (0, 0) => {
                    state.range_fine = value;
                }
                _ => {}
            },
            FixEventKind::NoteOn { velocity }
                if velocity > 0 && !is_drums(drum_channels, event.channel) =>
            {
                if let Some(last_bend_time) = state.last_bend_time
                    && state.ended_return
                    && state.last_onset != Some(event.time)
                    && is_stranded(event.time, state.bend, Some(last_bend_time), wait_gap)
                    && state.offset_cents() >= min_cents
                {
                    state.last_onset = Some(event.time);
                    found.push(Stranded {
                        channel: event.channel,
                        time: event.time,
                        bend: state.bend,
                        cents: state.offset_cents(),
                        last_bend_time,
                    });
                }
            }
            _ => {}
        }
    }

    found
}

/// Proposes [`Fix::RecenterBend`] for every channel with at least [`MIN_ONSETS`] stranded onsets
/// of at least [`MIN_CENTS`].
#[must_use]
pub fn detect(events: &[FixEvent], drum_channels: u16, wait_gap: u64) -> Vec<Fix> {
    stranded_onsets(events, drum_channels, wait_gap, MIN_CENTS)
        .iter()
        .enumerate()
        .filter(|(_, count)| **count >= MIN_ONSETS)
        .map(|(channel, _)| Fix::RecenterBend {
            channel: channel as u8,
        })
        .collect()
}

/// Human-readable log description for a recenter-bend fix.
#[must_use]
pub fn describe(channel: u8) -> String {
    format!("channel {channel}: a bend left off center is returned to center at the next note")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shared_rule_requires_gap_and_offset() {
        assert!(is_stranded(960, 6784, Some(480), 480));
        assert!(!is_stranded(959, 6784, Some(480), 480));
        assert!(!is_stranded(960, BEND_CENTER, Some(480), 480));
        assert!(!is_stranded(960, 6784, None, 480));
    }

    #[test]
    fn flags_return_that_stops_short_of_center() {
        let beat = 480_u64;
        let events = [
            // Gesture drops down to 4096 then ramps partway back to 6784 (still ~34 cents flat).
            FixEvent {
                time: 0,
                channel: 4,
                kind: FixEventKind::PitchBend { value: 4096 },
            },
            FixEvent {
                time: 120,
                channel: 4,
                kind: FixEventKind::PitchBend { value: 6784 },
            },
            FixEvent {
                time: 120 + beat,
                channel: 4,
                kind: FixEventKind::NoteOn { velocity: 100 },
            },
            FixEvent {
                time: 120 + beat * 2,
                channel: 4,
                kind: FixEventKind::NoteOn { velocity: 100 },
            },
        ];
        assert_eq!(
            detect(&events, 1 << 9, beat),
            vec![Fix::RecenterBend { channel: 4 }]
        );
    }

    fn bends(channel: u8, steps: &[(u64, i32)]) -> Vec<FixEvent> {
        steps
            .iter()
            .map(|&(time, offset)| FixEvent {
                time,
                channel,
                kind: FixEventKind::PitchBend {
                    value: u16::try_from(i32::from(BEND_CENTER) + offset).unwrap(),
                },
            })
            .collect()
    }

    fn notes(channel: u8, times: &[u64]) -> Vec<FixEvent> {
        times
            .iter()
            .map(|&time| FixEvent {
                time,
                channel,
                kind: FixEventKind::NoteOn { velocity: 100 },
            })
            .collect()
    }

    #[test]
    fn bends_sharing_a_timestamp_are_one_step_whatever_their_order() {
        let beat = 480_u64;
        // A return written on a coarse grid: up to full, then the way back shuffled into one
        // timestamp, ending a quarter of the way up (about 44 cents sharp).
        let mut events = bends(
            2,
            &[
                (0, 2144),
                (10, 8191),
                (20, 7072),
                (30, 5536),
                (40, 3520),
                (40, 576),
                (40, 0),
                (40, 1792),
            ],
        );
        events.extend(notes(2, &[40 + beat, 40 + beat * 2]));
        assert_eq!(
            detect(&events, 1 << 9, beat),
            vec![Fix::RecenterBend { channel: 2 }]
        );
    }

    #[test]
    fn a_held_bend_reached_in_one_timestamp_is_not_a_return() {
        let beat = 480_u64;
        // Down from a full bend to half, then up to full again inside one timestamp: what sounds
        // is a bend held at full, which is deliberate.
        let mut events = bends(5, &[(0, 8191), (10, 4096), (20, 1024), (20, 8191)]);
        events.extend(notes(5, &[20 + beat, 20 + beat * 2]));
        assert_eq!(detect(&events, 1 << 9, beat), vec![]);
    }
}
