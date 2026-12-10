//! SDL3_ttf font discovery, fallback chains, outlined text composition, texture caching, and
//! multi-size text drawing.
//!
//! Two levels of API are provided:
//!
//! - **Cached & outlined drawing** ([`TextCache`], [`TextStyle`], [`draw_text`],
//!   [`draw_wiped_line`], [`measure_line`]): for applications managing their own font sizes and
//!   drawing outlined or wiped text over backgrounds, with CJK detection (`saw_cjk`).
//! - **Multi-size [`Text`]**: a ready-to-use triple of sizes (main, small, tiny) with automatic
//!   system/bundled font discovery, CJK and Thai fallbacks, stand-in character substitution, and
//!   SDL debug-font fallback when no TrueType font loads.

#[cfg(target_os = "android")]
#[path = "android.rs"]
mod platform;
#[cfg(not(target_os = "android"))]
#[path = "other.rs"]
mod platform;

pub mod cache;
pub mod debug_font;
pub mod font;
pub mod text;

pub use crate::cache::{
    Align, Bitmap, LineMetrics, TextCache, TextStyle, WipeStyle, WipedLine, argb8888,
    compose_outlined, draw_text, draw_wiped_line, first_fitting, measure_line,
};
pub use crate::debug_font::{DebugTexts, draw_debug_text_scaled};
pub use crate::font::{
    ALL_SCRIPTS, CJK, JA, KO, MAX_FALLBACKS, SC, Scripts, TC, TH, TextError, attach_fallbacks,
    disable_kerning, find_fallback_fonts, find_font, font_candidates_summary, is_cjk, needs_cjk,
    open_font,
};
pub use crate::text::{FontProblem, Text};
