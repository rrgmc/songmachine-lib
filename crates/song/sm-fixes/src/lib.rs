//! Per-song corrections for defects in a MIDI file's own events.
//!
//! A fix depends only on what the MIDI file says, never on how a specific SoundFont renders it.
//! Detection operates on a time-base-agnostic stream of [`FixEvent`]s so callers can pass either
//! ticks or microseconds together with their chosen recenter wait gap.

pub mod force_program;
pub mod ignore_bank_select;
pub mod mute_channel;
pub mod recenter_bend;

use std::fmt;

/// The standard General MIDI drum channel (0-based channel 9, sheet channel 10).
pub const DRUM_CHANNEL: u8 = 9;

/// Number of MIDI channels.
pub const CHANNELS: usize = 16;

/// Bank Select coarse controller (CC 0).
pub const CC_BANK_SELECT_MSB: u8 = 0;

/// Bank Select fine controller (CC 32).
pub const CC_BANK_SELECT_LSB: u8 = 32;

/// Lowest bank number holding percussion kits or effects rather than melodic instruments (XG 126/127).
pub const FIRST_KIT_BANK: u8 = 126;

/// Channel Volume coarse controller (CC 7).
pub const CC_VOLUME: u8 = 7;

/// Reset All Controllers (CC 121), which resets pitch bend to center.
pub const CC_RESET_ALL_CONTROLLERS: u8 = 121;

/// Center of a 14-bit pitch bend value.
pub const BEND_CENTER: u16 = 8192;

/// Default wait gap in microseconds (0.5 s, one beat at 120 bpm) for callers without a tempo map.
pub const DEFAULT_RECENTER_GAP_US: u64 = 500_000;

/// Whether `channel` is marked as a drum channel in the 16-bit `drum_mask`.
#[must_use]
pub const fn is_drums(drum_mask: u16, channel: u8) -> bool {
    channel < 16 && (drum_mask & (1_u16 << channel)) != 0
}

/// Minimal MIDI event view consumed by fix detectors.
///
/// `time` is in the caller's chosen unit (ticks or microseconds), matching the `wait_gap` passed
/// to [`recenter_bend::detect`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FixEvent {
    /// Timestamp in ticks or microseconds.
    pub time: u64,
    /// MIDI channel (0–15).
    pub channel: u8,
    /// Event payload.
    pub kind: FixEventKind,
}

/// Event kinds inspected by fix detectors.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FixEventKind {
    /// Note-on message; velocity 0 is treated as note-off.
    NoteOn {
        /// Note velocity (1–127 sounds a note).
        velocity: u8,
    },
    /// Control change message.
    Controller {
        /// Controller number (0–127).
        controller: u8,
        /// Controller value (0–127).
        value: u8,
    },
    /// 14-bit pitch bend message centered at [`BEND_CENTER`].
    PitchBend {
        /// 14-bit unsigned value (`0..=16383`).
        value: u16,
    },
}

/// One correction to a song's MIDI event stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fix {
    /// Drop Bank Select (MSB and LSB) on one channel so Program Change uses the default bank.
    IgnoreBankSelect {
        /// 0-based MIDI channel (0–15).
        channel: u8,
    },
    /// Silence one channel entirely.
    MuteChannel {
        /// 0-based MIDI channel (0–15).
        channel: u8,
    },
    /// Play one channel on a chosen General MIDI program regardless of the file's program changes.
    ForceProgram {
        /// 0-based MIDI channel (0–15).
        channel: u8,
        /// General MIDI program number (0–127).
        program: u8,
    },
    /// Return one channel's pitch bend to center when a note starts on a bend the file left behind.
    RecenterBend {
        /// 0-based MIDI channel (0–15).
        channel: u8,
    },
    /// A fix written by a newer build, preserved verbatim as JSON text so round-tripping loses
    /// nothing. Never applied by this build.
    Unknown(String),
}

impl Fix {
    /// Whether this fix may apply automatically without curator confirmation.
    #[must_use]
    pub fn applies_itself(&self) -> bool {
        matches!(self, Self::IgnoreBankSelect { .. })
    }

    /// The MIDI channel this fix acts on, if it names one.
    #[must_use]
    pub fn channel(&self) -> Option<u8> {
        match self {
            Self::IgnoreBankSelect { channel }
            | Self::MuteChannel { channel }
            | Self::ForceProgram { channel, .. }
            | Self::RecenterBend { channel } => Some(*channel),
            Self::Unknown(_) => None,
        }
    }

    /// Wire key name for this fix, matching the `"fix"` field in JSON.
    #[must_use]
    pub fn key(&self) -> &'static str {
        match self {
            Self::IgnoreBankSelect { .. } => "ignore_bank_select",
            Self::MuteChannel { .. } => "mute_channel",
            Self::ForceProgram { .. } => "force_program",
            Self::RecenterBend { .. } => "recentre_bend",
            Self::Unknown(_) => "unknown",
        }
    }
}

impl fmt::Display for Fix {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::IgnoreBankSelect { channel } => {
                f.write_str(&ignore_bank_select::describe(*channel))
            }
            Self::MuteChannel { channel } => f.write_str(&mute_channel::describe(*channel)),
            Self::ForceProgram { channel, program } => {
                f.write_str(&force_program::describe(*channel, *program))
            }
            Self::RecenterBend { channel } => f.write_str(&recenter_bend::describe(*channel)),
            Self::Unknown(json) => write!(f, "unknown fix {json}, not applied"),
        }
    }
}

#[cfg(feature = "serde")]
mod serde_impl {
    use serde::de::Error as _;
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    use super::{CHANNELS, Fix, force_program};

    #[derive(Serialize, Deserialize)]
    #[serde(tag = "fix", rename_all = "snake_case", deny_unknown_fields)]
    enum Known {
        IgnoreBankSelect {
            channel: u8,
        },
        MuteChannel {
            channel: u8,
        },
        ForceProgram {
            channel: u8,
            program: u8,
        },
        // Wire format keeps the UK spelling so existing manifests stay compatible across apps.
        #[serde(rename = "recentre_bend")]
        RecenterBend {
            channel: u8,
        },
    }

    impl Serialize for Fix {
        fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
            match self {
                Self::IgnoreBankSelect { channel } => {
                    Known::IgnoreBankSelect { channel: *channel }.serialize(serializer)
                }
                Self::MuteChannel { channel } => {
                    Known::MuteChannel { channel: *channel }.serialize(serializer)
                }
                Self::ForceProgram { channel, program } => Known::ForceProgram {
                    channel: *channel,
                    program: *program,
                }
                .serialize(serializer),
                Self::RecenterBend { channel } => {
                    Known::RecenterBend { channel: *channel }.serialize(serializer)
                }
                Self::Unknown(raw) => {
                    let value = serde_json::from_str::<serde_json::Value>(raw)
                        .unwrap_or_else(|_| serde_json::Value::String(raw.clone()));
                    value.serialize(serializer)
                }
            }
        }
    }

    impl<'de> Deserialize<'de> for Fix {
        fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
            let value = serde_json::Value::deserialize(deserializer)?;
            match Known::deserialize(&value) {
                Ok(Known::IgnoreBankSelect { channel }) => {
                    check_channel::<D>(channel)?;
                    Ok(Self::IgnoreBankSelect { channel })
                }
                Ok(Known::MuteChannel { channel }) => {
                    check_channel::<D>(channel)?;
                    Ok(Self::MuteChannel { channel })
                }
                Ok(Known::ForceProgram { channel, program }) => {
                    check_channel::<D>(channel)?;
                    check_program::<D>(program)?;
                    Ok(Self::ForceProgram { channel, program })
                }
                Ok(Known::RecenterBend { channel }) => {
                    check_channel::<D>(channel)?;
                    Ok(Self::RecenterBend { channel })
                }
                Err(_) => Ok(Self::Unknown(value.to_string())),
            }
        }
    }

    fn check_channel<'de, D: Deserializer<'de>>(channel: u8) -> Result<(), D::Error> {
        if usize::from(channel) < CHANNELS {
            Ok(())
        } else {
            Err(D::Error::custom(format!(
                "channel {channel} is outside the sixteen MIDI channels"
            )))
        }
    }

    fn check_program<'de, D: Deserializer<'de>>(program: u8) -> Result<(), D::Error> {
        if u16::from(program) < force_program::PROGRAMS {
            Ok(())
        } else {
            Err(D::Error::custom(format!(
                "program {program} is outside the 128 General MIDI programs"
            )))
        }
    }
}

/// Flattened, heap-free per-channel fix table suitable for real-time audio callbacks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChannelFixes {
    /// Channels whose Bank Select (MSB and LSB) is dropped.
    pub ignore_bank: [bool; CHANNELS],
    /// Channels whose notes are silenced.
    pub mute: [bool; CHANNELS],
    /// Channels whose program changes are replaced with a chosen program.
    pub force_program: [Option<u8>; CHANNELS],
    /// Optional per-channel transpose in semitones.
    pub channel_transpose: [i8; CHANNELS],
    /// Channels whose pitch bend is recentered when a note starts on a stranded bend.
    pub recenter_bend: [bool; CHANNELS],
}

impl Default for ChannelFixes {
    fn default() -> Self {
        Self {
            ignore_bank: [false; CHANNELS],
            mute: [false; CHANNELS],
            force_program: [None; CHANNELS],
            channel_transpose: [0; CHANNELS],
            recenter_bend: [false; CHANNELS],
        }
    }
}

impl ChannelFixes {
    /// Whether no fixes are active on any channel.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

/// Flattens a slice of fixes into a [`ChannelFixes`] table, ignoring unknown or out-of-range
/// channels.
#[must_use]
pub fn resolve(fixes: &[Fix]) -> ChannelFixes {
    let mut resolved = ChannelFixes::default();
    for fix in fixes {
        match fix {
            Fix::IgnoreBankSelect { channel } if usize::from(*channel) < CHANNELS => {
                resolved.ignore_bank[usize::from(*channel)] = true;
            }
            Fix::MuteChannel { channel } if usize::from(*channel) < CHANNELS => {
                resolved.mute[usize::from(*channel)] = true;
            }
            Fix::ForceProgram { channel, program } if usize::from(*channel) < CHANNELS => {
                resolved.force_program[usize::from(*channel)] = Some(*program);
            }
            Fix::RecenterBend { channel } if usize::from(*channel) < CHANNELS => {
                resolved.recenter_bend[usize::from(*channel)] = true;
            }
            _ => {}
        }
    }
    resolved
}

/// One human-readable description per known fix, skipping [`Fix::Unknown`].
#[must_use]
pub fn describe(fixes: &[Fix]) -> Vec<String> {
    fixes
        .iter()
        .filter_map(|fix| match fix {
            Fix::Unknown(_) => None,
            known => Some(known.to_string()),
        })
        .collect()
}

/// Returns every MIDI channel (0–15) that plays at least one note-on (`velocity > 0`).
#[must_use]
pub fn channels_used(events: &[FixEvent]) -> Vec<u8> {
    let mut seen = [false; CHANNELS];
    for event in events {
        if let FixEventKind::NoteOn { velocity } = event.kind
            && velocity > 0
            && usize::from(event.channel) < CHANNELS
        {
            seen[usize::from(event.channel)] = true;
        }
    }
    (0..CHANNELS)
        .filter(|channel| seen[*channel])
        .map(|channel| channel as u8)
        .collect()
}

/// Runs automatic detection (`IgnoreBankSelect`), sorted by `(key, channel)`.
#[must_use]
pub fn automatic(events: &[FixEvent], drum_channels: u16) -> Vec<Fix> {
    let mut fixes = ignore_bank_select::detect(events, drum_channels);
    fixes.retain(Fix::applies_itself);
    fixes.sort_by_key(|fix| (fix.key(), fix.channel()));
    fixes
}

/// Runs suggested detection (`RecenterBend`), sorted by `(key, channel)`.
#[must_use]
pub fn suggested(events: &[FixEvent], drum_channels: u16, wait_gap: u64) -> Vec<Fix> {
    let mut fixes = recenter_bend::detect(events, drum_channels, wait_gap);
    fixes.retain(|fix| !fix.applies_itself());
    fixes.sort_by_key(|fix| (fix.key(), fix.channel()));
    fixes
}

/// Runs both [`automatic`] and [`suggested`] detection, sorted by `(key, channel)`.
#[must_use]
pub fn detect(events: &[FixEvent], drum_channels: u16, wait_gap: u64) -> Vec<Fix> {
    let mut fixes = automatic(events, drum_channels);
    fixes.extend(suggested(events, drum_channels, wait_gap));
    fixes.sort_by_key(|fix| (fix.key(), fix.channel()));
    fixes
}

#[cfg(all(test, feature = "serde"))]
mod tests {
    use super::*;

    #[test]
    fn unknown_fix_round_trips_preserving_all_fields() {
        let json = r#"{"fix":"swap_channels","from":3,"to":11}"#;
        let fix: Fix = serde_json::from_str(json).expect("reads as unknown");
        assert!(matches!(fix, Fix::Unknown(_)));

        let written = serde_json::to_string(&fix).expect("writes");
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&written).expect("re-reads"),
            serde_json::from_str::<serde_json::Value>(json).expect("re-reads"),
        );
    }

    #[test]
    fn known_fixes_round_trip_with_wire_names() {
        let recenter = Fix::RecenterBend { channel: 2 };
        let json = serde_json::to_string(&recenter).expect("writes");
        assert_eq!(json, r#"{"fix":"recentre_bend","channel":2}"#);
        assert_eq!(serde_json::from_str::<Fix>(&json).expect("reads"), recenter);

        let forced = Fix::ForceProgram {
            channel: 4,
            program: 52,
        };
        let json = serde_json::to_string(&forced).expect("writes");
        assert_eq!(json, r#"{"fix":"force_program","channel":4,"program":52}"#);
        assert_eq!(serde_json::from_str::<Fix>(&json).expect("reads"), forced);
    }

    #[test]
    fn rejects_out_of_range_channel_and_program() {
        assert!(serde_json::from_str::<Fix>(r#"{"fix":"mute_channel","channel":16}"#).is_err());
        assert!(
            serde_json::from_str::<Fix>(r#"{"fix":"force_program","channel":4,"program":128}"#)
                .is_err()
        );
    }

    #[test]
    fn resolves_into_channel_fixes() {
        let resolved = resolve(&[
            Fix::IgnoreBankSelect { channel: 4 },
            Fix::MuteChannel { channel: 7 },
            Fix::ForceProgram {
                channel: 2,
                program: 52,
            },
            Fix::RecenterBend { channel: 3 },
            Fix::Unknown("{\"fix\":\"future\"}".to_owned()),
        ]);
        assert!(resolved.ignore_bank[4]);
        assert!(resolved.mute[7]);
        assert_eq!(resolved.force_program[2], Some(52));
        assert!(resolved.recenter_bend[3]);
        assert!(!resolved.is_empty());
    }
}
