//! Detecting kit/effects Bank Select messages on melodic channels.

use crate::{CC_BANK_SELECT_MSB, CHANNELS, FIRST_KIT_BANK, Fix, FixEvent, FixEventKind, is_drums};

/// Detects non-drum channels that send Bank Select MSB >= [`FIRST_KIT_BANK`] and play at least one
/// note-on.
#[must_use]
pub fn detect(events: &[FixEvent], drum_channels: u16) -> Vec<Fix> {
    let mut flagged = [false; CHANNELS];
    let mut sounds = [false; CHANNELS];

    for event in events {
        let ch = usize::from(event.channel);
        if ch >= CHANNELS {
            continue;
        }
        match event.kind {
            FixEventKind::Controller { controller, value }
                if controller == CC_BANK_SELECT_MSB
                    && value >= FIRST_KIT_BANK
                    && !is_drums(drum_channels, event.channel) =>
            {
                flagged[ch] = true;
            }
            FixEventKind::NoteOn { velocity } if velocity > 0 => {
                sounds[ch] = true;
            }
            _ => {}
        }
    }

    (0..CHANNELS)
        .filter(|&ch| flagged[ch] && sounds[ch])
        .map(|ch| Fix::IgnoreBankSelect { channel: ch as u8 })
        .collect()
}

/// Human-readable log description for an ignore-bank-select fix.
#[must_use]
pub fn describe(channel: u8) -> String {
    format!("channel {channel}: bank select ignored")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::DRUM_CHANNEL;

    #[test]
    fn flags_melodic_channel_with_kit_bank_and_notes() {
        let events = [
            FixEvent {
                time: 0,
                channel: 2,
                kind: FixEventKind::Controller {
                    controller: CC_BANK_SELECT_MSB,
                    value: 127,
                },
            },
            FixEvent {
                time: 10,
                channel: 2,
                kind: FixEventKind::NoteOn { velocity: 100 },
            },
            // Drum channel ignored.
            FixEvent {
                time: 0,
                channel: DRUM_CHANNEL,
                kind: FixEventKind::Controller {
                    controller: CC_BANK_SELECT_MSB,
                    value: 127,
                },
            },
            FixEvent {
                time: 10,
                channel: DRUM_CHANNEL,
                kind: FixEventKind::NoteOn { velocity: 100 },
            },
        ];
        assert_eq!(
            detect(&events, 1 << DRUM_CHANNEL),
            vec![Fix::IgnoreBankSelect { channel: 2 }]
        );
    }
}
