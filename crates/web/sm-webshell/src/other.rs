//! Non-Windows stand-in for window icons (macOS reads `CFBundleIconFile` from the app bundle).

use tao::window::{Icon, WindowBuilder};

/// Returns `builder` unchanged on macOS, where the app bundle provides the icon.
#[must_use]
pub fn with_icons(builder: WindowBuilder) -> WindowBuilder {
    builder
}

/// Returns `builder` unchanged on macOS, where the app bundle provides the icon.
#[must_use]
pub fn with_icons_or(
    builder: WindowBuilder,
    _fallback: impl FnMut() -> Option<Icon>,
) -> WindowBuilder {
    builder
}
