//! Publishing the Android `JavaVM` and `Activity` to `ndk-context`, and calling the Activity via
//! JNI.
//!
//! `cpal`'s AAudio backend and `midir`'s AMidi backend both reach Java through
//! `ndk_context::android_context()`, which reads a `JavaVM*` and an `Activity` global reference
//! from a static in `ndk-context`. When SDL owns the Activity, nothing publishes those handles
//! automatically, so the first audio or MIDI call panics with `android context was not
//! initialized`.
//!
//! - **The VM comes from `JNI_OnLoad`** ([`on_load`]): Android passes `JavaVM*` when
//!   `System.loadLibrary` loads the app's library, before `SDL_main`.
//! - **The Activity comes from the caller** ([`publish`]): typically SDL's
//!   `SDL_GetAndroidActivity()`, whose local reference is promoted to a never-released global
//!   reference and handed to `ndk-context` once.

use std::ffi::c_void;
use std::sync::atomic::{AtomicPtr, Ordering};

/// JNI 1.6 (`JNI_VERSION_1_6`), the value `JNI_OnLoad` returns.
///
/// Predates every Android release supported by the applications; nothing here uses a newer JNI
/// version.
pub const JNI_VERSION_1_6: i32 = 0x0001_0006;

/// The `JavaVM*` captured in `JNI_OnLoad`; null until then and everywhere off Android.
static JAVA_VM: AtomicPtr<c_void> = AtomicPtr::new(std::ptr::null_mut());

/// Records the `JavaVM*` that Android's loader passed to `JNI_OnLoad`, for [`publish`].
///
/// Only stores the pointer: the Java side is only half initialized during `JNI_OnLoad`, so no JNI
/// calls should happen there.
pub fn on_load(vm: *mut c_void) {
    JAVA_VM.store(vm, Ordering::Release);
}

#[cfg(target_os = "android")]
#[path = "context/android.rs"]
mod platform;
#[cfg(not(target_os = "android"))]
#[path = "context/other.rs"]
mod platform;

pub use platform::{call_activity_bool, publish, read_jstring};
