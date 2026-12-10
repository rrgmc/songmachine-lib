//! Android audio focus: requesting focus while playing, abandoning it when paused or backgrounded,
//! and translating `AudioManager` focus-change callbacks into playback commands.
//!
//! The policy ([`from_code`], [`action`], [`Focus`]) is pure Rust and tested on every platform.
//! The JNI calls (`requestAudioFocus` / `abandonAudioFocus` on the published Activity) and the
//! atomic listener store live in `audiofocus/android.rs`, with no-op stand-ins in
//! `audiofocus/other.rs`.

/// What Android reported about audio focus: the four `AUDIOFOCUS_*` changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    /// Another app owns audio focus permanently.
    Lost,
    /// Another app needs audio focus temporarily (for example a phone call).
    LostForNow,
    /// Another app plays over the top while Android ducks this app's volume (for example a chime).
    Ducked,
    /// Audio focus returned to this app.
    Regained,
}

/// Stable `android.media.AudioManager` constants.
mod code {
    /// `AUDIOFOCUS_GAIN`.
    pub const GAIN: i32 = 1;
    /// `AUDIOFOCUS_LOSS`.
    pub const LOSS: i32 = -1;
    /// `AUDIOFOCUS_LOSS_TRANSIENT`.
    pub const LOSS_TRANSIENT: i32 = -2;
    /// `AUDIOFOCUS_LOSS_TRANSIENT_CAN_DUCK`.
    pub const LOSS_TRANSIENT_CAN_DUCK: i32 = -3;
}

/// Decodes the integer Android passes to `OnAudioFocusChangeListener.onAudioFocusChange`.
///
/// Unknown values return `None` rather than guessing.
#[must_use]
pub fn from_code(value: i32) -> Option<Change> {
    match value {
        code::GAIN => Some(Change::Regained),
        code::LOSS => Some(Change::Lost),
        code::LOSS_TRANSIENT => Some(Change::LostForNow),
        code::LOSS_TRANSIENT_CAN_DUCK => Some(Change::Ducked),
        _ => None,
    }
}

/// Playback action produced by an audio focus change.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    /// Pause playback.
    Pause,
    /// Resume playback that was paused due to a transient focus loss.
    Play,
}

/// Decides what to do about `change` and whether playback is owed afterwards.
///
/// `owed` tracks whether playback was paused by a transient loss (such as a phone call): only an
/// owed song resumes on [`Change::Regained`], so a song the user paused manually never
/// auto-resumes. [`Change::Ducked`] returns `None` so playback continues while Android lowers the
/// volume.
#[must_use]
pub fn action(change: Change, owed: bool) -> (Option<Command>, bool) {
    match change {
        Change::Lost => (Some(Command::Pause), false),
        Change::LostForNow => (Some(Command::Pause), true),
        Change::Ducked => (None, owed),
        Change::Regained if owed => (Some(Command::Play), false),
        Change::Regained => (None, false),
    }
}

/// Per-app audio focus state, settled once per frame.
#[derive(Debug, Default)]
pub struct Focus {
    /// Whether the app currently holds audio focus.
    held: bool,
    /// Whether playback was paused for a transient loss and should resume when focus returns.
    owed: bool,
}

impl Focus {
    /// Drains any pending focus change from Android, returns the playback [`Command`] (if any),
    /// and requests or abandons focus to match whether playback is active.
    pub fn settle(&mut self, playing: bool) -> Option<Command> {
        self.settle_with(take(), playing, request, abandon)
    }

    /// Testable core of [`Self::settle`], taking platform callbacks explicitly.
    pub fn settle_with(
        &mut self,
        change: Option<Change>,
        playing: bool,
        request_fn: impl FnOnce() -> bool,
        abandon_fn: impl FnOnce(),
    ) -> Option<Command> {
        let mut command = None;
        if let Some(change) = change {
            tracing::debug!(?change, owed = self.owed, "audio focus changed");
            let (said, owed) = action(change, self.owed);
            self.owed = owed;
            // Suppress redundant Pause when already paused, or Play when already playing.
            command = said.filter(|c| (*c == Command::Pause) == playing);
        }
        let will_play = match command {
            Some(Command::Pause) => false,
            Some(Command::Play) => true,
            None => playing,
        };
        if will_play && command.is_none() {
            // The user resumed manually: clear any pending debt.
            self.owed = false;
        }
        if will_play && !self.held {
            self.held = request_fn();
        } else if !will_play && self.held && !self.owed {
            abandon_fn();
            self.held = false;
        }
        command
    }

    /// Releases focus and clears any pending resume debt when leaving the foreground.
    pub fn leave(&mut self) {
        self.owed = false;
        if self.held {
            abandon();
            self.held = false;
        }
    }
}

#[cfg(target_os = "android")]
#[path = "audiofocus/android.rs"]
mod platform;
#[cfg(not(target_os = "android"))]
#[path = "audiofocus/other.rs"]
mod platform;

pub use platform::{abandon, report, request, take};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_four_codes_are_the_four_cases() {
        assert_eq!(from_code(1), Some(Change::Regained));
        assert_eq!(from_code(-1), Some(Change::Lost));
        assert_eq!(from_code(-2), Some(Change::LostForNow));
        assert_eq!(from_code(-3), Some(Change::Ducked));
        for stranger in [0, 2, -4, i32::MIN, i32::MAX] {
            assert_eq!(from_code(stranger), None, "{stranger}");
        }
    }

    #[test]
    fn what_each_change_asks_for() {
        let pause = Some(Command::Pause);
        let play = Some(Command::Play);
        let cases = [
            (Change::Lost, false, pause, false),
            (Change::Lost, true, pause, false),
            (Change::LostForNow, false, pause, true),
            (Change::LostForNow, true, pause, true),
            (Change::Ducked, false, None, false),
            (Change::Ducked, true, None, true),
            (Change::Regained, false, None, false),
            (Change::Regained, true, play, false),
        ];
        for (change, owed, want, want_owed) in cases {
            assert_eq!(
                action(change, owed),
                (want, want_owed),
                "{change:?} owed={owed}"
            );
        }
    }

    fn frame(
        focus: &mut Focus,
        change: Option<Change>,
        playing: bool,
    ) -> (Option<Command>, &'static str) {
        let asked = std::cell::Cell::new("");
        let command = focus.settle_with(
            change,
            playing,
            || {
                asked.set("request");
                true
            },
            || asked.set("abandon"),
        );
        (command, asked.get())
    }

    #[test]
    fn held_only_while_playing() {
        let mut focus = Focus::default();
        assert_eq!(frame(&mut focus, None, false), (None, ""));
        assert_eq!(frame(&mut focus, None, true), (None, "request"));
        assert_eq!(frame(&mut focus, None, true), (None, ""), "once");
        assert_eq!(frame(&mut focus, None, false), (None, "abandon"));
        assert_eq!(frame(&mut focus, None, false), (None, ""), "once");
    }

    #[test]
    fn a_call_pauses_and_comes_back() {
        let mut focus = Focus::default();
        frame(&mut focus, None, true);
        assert_eq!(
            frame(&mut focus, Some(Change::LostForNow), true),
            (Some(Command::Pause), ""),
            "paused, and the request kept"
        );
        assert_eq!(
            frame(&mut focus, None, false),
            (None, ""),
            "kept while owed"
        );
        assert_eq!(
            frame(&mut focus, Some(Change::Regained), false),
            (Some(Command::Play), "")
        );
        assert_eq!(frame(&mut focus, None, true), (None, ""));
    }

    #[test]
    fn another_player_pauses_for_good() {
        let mut focus = Focus::default();
        frame(&mut focus, None, true);
        assert_eq!(
            frame(&mut focus, Some(Change::Lost), true),
            (Some(Command::Pause), "abandon")
        );
        assert_eq!(frame(&mut focus, Some(Change::Regained), false), (None, ""));
    }

    #[test]
    fn nothing_resumes_what_the_person_paused() {
        let mut focus = Focus::default();
        frame(&mut focus, None, true);
        frame(&mut focus, None, false);
        assert_eq!(frame(&mut focus, Some(Change::Regained), false), (None, ""));
    }

    #[test]
    fn played_by_hand_pays_the_debt() {
        let mut focus = Focus::default();
        frame(&mut focus, None, true);
        frame(&mut focus, Some(Change::LostForNow), true);
        frame(&mut focus, None, true);
        frame(&mut focus, None, false);
        assert_eq!(frame(&mut focus, Some(Change::Regained), false), (None, ""));
    }

    #[test]
    fn a_chime_is_played_through() {
        let mut focus = Focus::default();
        frame(&mut focus, None, true);
        assert_eq!(frame(&mut focus, Some(Change::Ducked), true), (None, ""));
    }
}
