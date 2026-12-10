//! Active Sensing liveness watch for MIDI keyboards, independent of any MIDI backend.
//!
//! Some keyboards send Active Sensing (`0xFE`) several times a second. When such a keyboard is
//! switched off, Active Sensing stops immediately, while the OS output port can stay listed and
//! accept writes for half a minute or more. After that, existing connections remain dead even when
//! the keyboard powers back on, so both input and output must be reopened.
//!
//! Rule: once Active Sensing has arrived from the matching input, [`SENSING_TIMEOUT`] without it
//! marks the keyboard [`Presence::Absent`]. The sender drops the output and reopens the input on
//! each port check until Active Sensing returns. Devices that never send Active Sensing remain
//! [`Presence::Unknown`] and are never judged this way.

use std::time::{Duration, Instant};

/// MIDI Active Sensing status byte (`0xFE`).
pub const ACTIVE_SENSING: u8 = 0xFE;

/// How long without Active Sensing means the keyboard is gone.
///
/// The MIDI specification allows 300 ms between messages; keyboards that send Active Sensing
/// typically send it about 5 times per second.
pub const SENSING_TIMEOUT: Duration = Duration::from_secs(1);

/// What is known about a keyboard from its Active Sensing stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Presence {
    /// The device has never sent Active Sensing, so liveness cannot be inferred from it.
    Unknown,
    /// Active Sensing arrived within the last [`SENSING_TIMEOUT`].
    Present,
    /// Active Sensing was seen previously, but none lately (or the input closed).
    Absent,
}

/// What a MIDI sender should do with its output and liveness input.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    /// Leave existing connections as they are.
    Keep,
    /// The keyboard is gone: drop the output without silencing it and keep listening.
    Drop,
    /// Open the output port.
    Open,
    /// The keyboard is still absent: reopen the input and wait for Active Sensing.
    Listen,
}

/// Tracks Active Sensing seen from the chosen device.
#[derive(Debug, Default, Clone)]
pub struct Watch {
    /// Whether the device has sent Active Sensing since it was chosen.
    sends_sensing: bool,
    /// The latest Active Sensing timestamp on the currently open input.
    last: Option<Instant>,
}

impl Watch {
    /// Records an Active Sensing message received at `at`.
    pub fn heard(&mut self, at: Instant) {
        self.sends_sensing = true;
        self.last = Some(self.last.map_or(at, |last| last.max(at)));
    }

    /// Forgets the Active Sensing state of an input that just closed.
    pub fn input_closed(&mut self) {
        self.last = None;
    }

    /// Counts `now` as if Active Sensing had arrived, if this device uses Active Sensing.
    ///
    /// Useful after operations during which a keyboard may briefly pause Active Sensing (for
    /// example, a GM System On reset or a file transfer).
    pub fn excuse(&mut self, now: Instant) {
        if self.sends_sensing {
            self.heard(now);
        }
    }

    /// What Active Sensing says about the keyboard at `now`.
    #[must_use]
    pub fn presence(&self, now: Instant) -> Presence {
        if !self.sends_sensing {
            return Presence::Unknown;
        }
        match self.last {
            Some(last) if now.saturating_duration_since(last) <= SENSING_TIMEOUT => {
                Presence::Present
            }
            _ => Presence::Absent,
        }
    }

    /// Decides what to do with the output at `now`.
    ///
    /// `open` indicates whether the output is currently open; `check` indicates whether this is a
    /// periodic port-check tick (the only time connections are opened).
    #[must_use]
    pub fn action(&self, open: bool, check: bool, now: Instant) -> Verdict {
        match (open, self.presence(now)) {
            (true, Presence::Absent) => Verdict::Drop,
            (true, _) => Verdict::Keep,
            (false, _) if !check => Verdict::Keep,
            (false, Presence::Absent) => Verdict::Listen,
            (false, _) => Verdict::Open,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    #[test]
    fn a_device_without_active_sensing_keeps_normal_behavior() {
        let t = Instant::now();
        let watch = Watch::default();
        assert_eq!(watch.presence(t + ms(5000)), Presence::Unknown);
        assert_eq!(watch.action(true, true, t + ms(5000)), Verdict::Keep);
        assert_eq!(watch.action(false, true, t), Verdict::Open);
        assert_eq!(watch.action(false, false, t), Verdict::Keep);
    }

    #[test]
    fn a_second_without_active_sensing_drops_the_output() {
        let t = Instant::now();
        let mut watch = Watch::default();
        watch.heard(t);
        watch.heard(t + ms(200));
        assert_eq!(watch.action(true, false, t + ms(1200)), Verdict::Keep);
        assert_eq!(watch.action(true, false, t + ms(1201)), Verdict::Drop);
        assert_eq!(watch.presence(t + ms(1201)), Presence::Absent);
        // An older message arriving late does not move the time back.
        watch.heard(t + ms(100));
        assert_eq!(watch.action(true, false, t + ms(1201)), Verdict::Drop);
    }

    #[test]
    fn while_gone_each_check_listens_afresh_until_active_sensing_returns() {
        let t = Instant::now();
        let mut watch = Watch::default();
        watch.heard(t);
        assert_eq!(watch.action(false, false, t + ms(2000)), Verdict::Keep);
        assert_eq!(watch.action(false, true, t + ms(2000)), Verdict::Listen);
        watch.input_closed();
        assert_eq!(watch.action(false, true, t + ms(3000)), Verdict::Listen);
        watch.input_closed();
        watch.heard(t + ms(3200));
        assert_eq!(watch.action(false, true, t + ms(4000)), Verdict::Open);
        assert_eq!(watch.action(true, false, t + ms(4000)), Verdict::Keep);
    }

    #[test]
    fn excuse_bridges_a_brief_pause() {
        let t = Instant::now();
        let mut watch = Watch::default();
        watch.excuse(t + ms(5000));
        assert_eq!(watch.presence(t + ms(5000)), Presence::Unknown);
        watch.heard(t);
        watch.excuse(t + ms(5000));
        assert_eq!(watch.action(true, false, t + ms(5500)), Verdict::Keep);
        assert_eq!(watch.action(true, false, t + ms(6500)), Verdict::Drop);
    }

    #[test]
    fn a_closed_input_counts_as_absent_once_active_sensing_was_seen() {
        let t = Instant::now();
        let mut watch = Watch::default();
        watch.heard(t);
        watch.input_closed();
        assert_eq!(watch.presence(t), Presence::Absent);
        assert_eq!(watch.action(false, true, t), Verdict::Listen);
    }
}
