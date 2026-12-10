//! Muting channels, including detecting channels held at volume 0 under every note.

use crate::{CC_VOLUME, CHANNELS, Fix, FixEvent, FixEventKind};

/// General MIDI default channel volume when no CC 7 has been sent.
const DEFAULT_VOLUME: u8 = 100;

/// Returns a per-channel mask of channels that play at least one note while volume (CC 7) is 0
/// and never play a note while volume is non-zero.
#[must_use]
pub fn silent_channels(events: &[FixEvent]) -> [bool; CHANNELS] {
    let mut volume = [DEFAULT_VOLUME; CHANNELS];
    let mut heard = [false; CHANNELS];
    let mut unheard = [false; CHANNELS];

    for event in events {
        let ch = usize::from(event.channel);
        if ch >= CHANNELS {
            continue;
        }
        match event.kind {
            FixEventKind::Controller { controller, value } if controller == CC_VOLUME => {
                volume[ch] = value;
            }
            FixEventKind::NoteOn { velocity } if velocity > 0 => {
                if volume[ch] == 0 {
                    unheard[ch] = true;
                } else {
                    heard[ch] = true;
                }
            }
            _ => {}
        }
    }

    std::array::from_fn(|ch| unheard[ch] && !heard[ch])
}

/// Emits [`Fix::MuteChannel`] for every channel reported by [`silent_channels`].
#[must_use]
pub fn detect_silent(events: &[FixEvent]) -> Vec<Fix> {
    silent_channels(events)
        .into_iter()
        .enumerate()
        .filter_map(|(ch, is_silent)| is_silent.then_some(Fix::MuteChannel { channel: ch as u8 }))
        .collect()
}

/// Human-readable log description for a mute-channel fix.
#[must_use]
pub fn describe(channel: u8) -> String {
    format!("channel {channel}: muted")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_only_channels_held_at_zero_for_every_note() {
        let events = [
            FixEvent {
                time: 0,
                channel: 0,
                kind: FixEventKind::Controller {
                    controller: CC_VOLUME,
                    value: 0,
                },
            },
            FixEvent {
                time: 10,
                channel: 0,
                kind: FixEventKind::NoteOn { velocity: 100 },
            },
            FixEvent {
                time: 0,
                channel: 1,
                kind: FixEventKind::Controller {
                    controller: CC_VOLUME,
                    value: 0,
                },
            },
            FixEvent {
                time: 10,
                channel: 1,
                kind: FixEventKind::NoteOn { velocity: 100 },
            },
            FixEvent {
                time: 20,
                channel: 1,
                kind: FixEventKind::Controller {
                    controller: CC_VOLUME,
                    value: 80,
                },
            },
            FixEvent {
                time: 30,
                channel: 1,
                kind: FixEventKind::NoteOn { velocity: 100 },
            },
        ];
        assert_eq!(
            detect_silent(&events),
            vec![Fix::MuteChannel { channel: 0 }]
        );
    }
}
