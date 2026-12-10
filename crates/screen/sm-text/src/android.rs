//! Android: where the app's own `assets` are, which SDL answers.

use std::path::PathBuf;

/// The folder holding the app's own `assets`: on Android the app's internal folder
/// (`SDL_GetAndroidInternalStoragePath`), where APK assets are unpacked at startup so SDL_ttf can
/// open them by path.
#[expect(
    unsafe_code,
    reason = "calling SDL's C function and reading the string it owns; null is checked first"
)]
pub(crate) fn bundled_root() -> Option<PathBuf> {
    // SAFETY: no arguments; SDL owns the returned string for the process, and null means it could
    // not tell.
    let raw = unsafe { sdl3::sys::system::SDL_GetAndroidInternalStoragePath() };
    if raw.is_null() {
        return None;
    }
    // SAFETY: non-null and NUL-terminated, by SDL's contract, and alive for the process.
    let text = unsafe { std::ffi::CStr::from_ptr(raw) };
    text.to_str().ok().map(PathBuf::from)
}
