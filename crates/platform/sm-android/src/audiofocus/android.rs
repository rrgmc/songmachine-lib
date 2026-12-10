//! Android implementation of audio focus JNI calls and listener store.

use std::sync::atomic::{AtomicI32, Ordering};

use super::{Change, from_code};

/// The last change Android reported, until drained by [`take`]; [`NONE`] when none is pending.
///
/// Written on Android's main thread (where blocking risks an ANR) and read on the app thread, so
/// this is a single atomic integer.
static REPORTED: AtomicI32 = AtomicI32::new(NONE);

/// Sentinel meaning nothing has been reported; zero is none of Android's `AUDIOFOCUS_*` codes.
const NONE: i32 = 0;

/// Records a focus-change code delivered to `OnAudioFocusChangeListener.onAudioFocusChange`.
///
/// Safe to call from Android's main thread in a JNI export: performs one atomic store and never
/// panics.
pub fn report(change: i32) {
    REPORTED.store(change, Ordering::Release);
}

/// Drains the last reported focus change, returning `None` if none arrived since the previous call.
#[must_use]
pub fn take() -> Option<Change> {
    match REPORTED.swap(NONE, Ordering::AcqRel) {
        NONE => None,
        value => from_code(value),
    }
}

/// Calls `requestAudioFocus()` on the published Activity.
///
/// Returns `true` if JNI cannot reach Java so playback is not silently blocked on a bridge error.
#[must_use]
pub fn request() -> bool {
    crate::context::call_activity_bool("requestAudioFocus").unwrap_or_else(|error| {
        tracing::warn!(%error, "could not ask for audio focus");
        true
    })
}

/// Calls `abandonAudioFocus()` on the published Activity.
pub fn abandon() {
    if let Err(error) = crate::context::call_activity_bool("abandonAudioFocus") {
        tracing::warn!(%error, "could not give audio focus back");
    }
}
