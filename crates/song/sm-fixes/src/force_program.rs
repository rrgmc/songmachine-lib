//! Forcing one MIDI channel onto a chosen General MIDI program.

use crate::{CHANNELS, DRUM_CHANNEL};

/// Number of General MIDI 1 programs (0–127).
pub const PROGRAMS: u16 = 128;

/// Whether `channel` may be given a forced melodic program (any non-drum channel 0–15).
#[must_use]
pub fn allows(channel: u8) -> bool {
    channel != DRUM_CHANNEL && usize::from(channel) < CHANNELS
}

/// Human-readable log description for a forced program fix.
#[must_use]
pub fn describe(channel: u8, program: u8) -> String {
    format!("channel {channel}: played as {}", program_name(program))
}

/// General MIDI 1 program name for 0-based wire program number `program`.
#[must_use]
pub fn program_name(program: u8) -> String {
    GM_PROGRAMS
        .get(usize::from(program))
        .map(|name| (*name).to_owned())
        .unwrap_or_else(|| format!("program {program}"))
}

/// General MIDI 1 sound set names in sentence case, indexed by 0-based program number.
pub const GM_PROGRAMS: [&str; PROGRAMS as usize] = [
    "Acoustic grand piano",
    "Bright acoustic piano",
    "Electric grand piano",
    "Honky-tonk piano",
    "Electric piano 1",
    "Electric piano 2",
    "Harpsichord",
    "Clavi",
    "Celesta",
    "Glockenspiel",
    "Music box",
    "Vibraphone",
    "Marimba",
    "Xylophone",
    "Tubular bells",
    "Dulcimer",
    "Drawbar organ",
    "Percussive organ",
    "Rock organ",
    "Church organ",
    "Reed organ",
    "Accordion",
    "Harmonica",
    "Tango accordion",
    "Acoustic guitar (nylon)",
    "Acoustic guitar (steel)",
    "Electric guitar (jazz)",
    "Electric guitar (clean)",
    "Electric guitar (muted)",
    "Overdriven guitar",
    "Distortion guitar",
    "Guitar harmonics",
    "Acoustic bass",
    "Electric bass (finger)",
    "Electric bass (pick)",
    "Fretless bass",
    "Slap bass 1",
    "Slap bass 2",
    "Synth bass 1",
    "Synth bass 2",
    "Violin",
    "Viola",
    "Cello",
    "Contrabass",
    "Tremolo strings",
    "Pizzicato strings",
    "Orchestral harp",
    "Timpani",
    "String ensemble 1",
    "String ensemble 2",
    "Synth strings 1",
    "Synth strings 2",
    "Choir aahs",
    "Voice oohs",
    "Synth voice",
    "Orchestra hit",
    "Trumpet",
    "Trombone",
    "Tuba",
    "Muted trumpet",
    "French horn",
    "Brass section",
    "Synth brass 1",
    "Synth brass 2",
    "Soprano sax",
    "Alto sax",
    "Tenor sax",
    "Baritone sax",
    "Oboe",
    "English horn",
    "Bassoon",
    "Clarinet",
    "Piccolo",
    "Flute",
    "Recorder",
    "Pan flute",
    "Blown bottle",
    "Shakuhachi",
    "Whistle",
    "Ocarina",
    "Lead 1 (square)",
    "Lead 2 (sawtooth)",
    "Lead 3 (calliope)",
    "Lead 4 (chiff)",
    "Lead 5 (charang)",
    "Lead 6 (voice)",
    "Lead 7 (fifths)",
    "Lead 8 (bass + lead)",
    "Pad 1 (new age)",
    "Pad 2 (warm)",
    "Pad 3 (polysynth)",
    "Pad 4 (choir)",
    "Pad 5 (bowed)",
    "Pad 6 (metallic)",
    "Pad 7 (halo)",
    "Pad 8 (sweep)",
    "FX 1 (rain)",
    "FX 2 (soundtrack)",
    "FX 3 (crystal)",
    "FX 4 (atmosphere)",
    "FX 5 (brightness)",
    "FX 6 (goblins)",
    "FX 7 (echoes)",
    "FX 8 (sci-fi)",
    "Sitar",
    "Banjo",
    "Shamisen",
    "Koto",
    "Kalimba",
    "Bag pipe",
    "Fiddle",
    "Shanai",
    "Tinkle bell",
    "Agogo",
    "Steel drums",
    "Woodblock",
    "Taiko drum",
    "Melodic tom",
    "Synth drum",
    "Reverse cymbal",
    "Guitar fret noise",
    "Breath noise",
    "Seashore",
    "Bird tweet",
    "Telephone ring",
    "Helicopter",
    "Applause",
    "Gunshot",
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drum_channel_is_disallowed() {
        assert!(!allows(DRUM_CHANNEL));
        assert!(allows(0) && allows(15));
        assert!(!allows(16));
    }

    #[test]
    fn program_names_are_zero_based() {
        assert_eq!(program_name(0), "Acoustic grand piano");
        assert_eq!(program_name(52), "Choir aahs");
        assert_eq!(program_name(127), "Gunshot");
        assert_eq!(program_name(128), "program 128");
    }
}
