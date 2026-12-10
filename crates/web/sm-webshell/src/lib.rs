//! Shared `tao`/`wry` desktop shell helpers: opening window geometry and Windows icon slots.
//!
//! Each application keeps its own event loop, tray, menu bar, and shutdown policy; this crate
//! holds the shared window-placement arithmetic and Windows two-slot icon wiring.
//!
//! `opening_geometry`, `with_icons`, and `with_icons_or` are compiled only on Windows and macOS so
//! workspace builds on Linux do not pull in `tao`'s gtk3 backend. The geometry arithmetic and its
//! unit tests compile and run on every platform.

// `fit` and `center` are called by `opening_geometry` (Windows/macOS only), and tested everywhere.
#![cfg_attr(not(any(windows, target_os = "macos")), allow(dead_code))]

#[cfg(any(windows, target_os = "macos"))]
use tao::dpi::{LogicalPosition, LogicalSize};
#[cfg(any(windows, target_os = "macos"))]
use tao::event_loop::EventLoop;

#[cfg(windows)]
#[path = "windows.rs"]
mod icons;
#[cfg(target_os = "macos")]
#[path = "other.rs"]
mod icons;

#[cfg(any(windows, target_os = "macos"))]
pub use icons::{with_icons, with_icons_or};

/// How much of the screen a window may take before it is clamped to fit.
const SCREEN_SHARE: f64 = 0.9;

/// Clamps a wanted size to what the screen will take, each axis independently.
fn fit(wanted: (f64, f64), screen: (f64, f64)) -> (f64, f64) {
    (
        wanted.0.min(screen.0 * SCREEN_SHARE),
        wanted.1.min(screen.1 * SCREEN_SHARE),
    )
}

/// The top-left corner that centers a window on a screen, clamped at zero so the title bar stays
/// reachable.
fn center(screen: (f64, f64), window: (f64, f64)) -> (f64, f64) {
    (
        ((screen.0 - window.0) / 2.0).max(0.0),
        ((screen.1 - window.1) / 2.0).max(0.0),
    )
}

/// Computes the opening size (clamped to 90% of the primary monitor) and centered position for a
/// window requesting `wanted` logical pixels.
///
/// If no primary monitor is reported (for example, in a headless session), returns `wanted` with
/// no position so the OS cascade decides.
#[cfg(any(windows, target_os = "macos"))]
#[must_use]
pub fn opening_geometry<T>(
    event_loop: &EventLoop<T>,
    wanted: (f64, f64),
) -> (LogicalSize<f64>, Option<LogicalPosition<f64>>) {
    let Some(monitor) = event_loop.primary_monitor() else {
        return (LogicalSize::new(wanted.0, wanted.1), None);
    };
    let scale = monitor.scale_factor();
    let screen = monitor.size().to_logical::<f64>(scale);
    let corner = monitor.position().to_logical::<f64>(scale);
    let (width, height) = fit(wanted, (screen.width, screen.height));
    let (left, top) = center((screen.width, screen.height), (width, height));
    (
        LogicalSize::new(width, height),
        Some(LogicalPosition::new(corner.x + left, corner.y + top)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_window_never_opens_bigger_than_the_screen() {
        let (width, height) = fit((1500.0, 900.0), (1280.0, 720.0));
        assert!(width <= 1280.0 * SCREEN_SHARE, "width {width}");
        assert!(height <= 720.0 * SCREEN_SHARE, "height {height}");

        let (width, _) = fit((520.0, 900.0), (2560.0, 1080.0));
        assert_eq!(width, 520.0, "an axis with room must not be clamped");

        assert_eq!(fit((1400.0, 900.0), (2560.0, 1440.0)), (1400.0, 900.0));
    }

    #[test]
    fn a_window_opens_in_the_middle_of_the_screen() {
        assert_eq!(center((1000.0, 800.0), (400.0, 200.0)), (300.0, 300.0));
        assert_eq!(center((400.0, 300.0), (1500.0, 900.0)), (0.0, 0.0));
    }
}
