//! SDL3 2D widgets, vector glyphs, triangle batching, color math, theming, and D-pad focus.
//!
//! Text is drawn through [`sm_text`]. Applications pass their own [`Theme`], [`Scale`] (mouse,
//! touch, or TV), hit type `H`, and optional custom [`Picture`] type `P`.

pub mod color;
pub mod glyph;
pub mod shapes;
pub mod widget;

pub use sm_text::{DebugTexts, FontProblem, Text, draw_debug_text_scaled};

pub use crate::color::Rgb;
pub use crate::glyph::{Glyph, Grid, Picture};
pub use crate::shapes::Shapes;
pub use crate::widget::{
    Align, Direction, Kind, Layer, Mode, Scale, SidePanel, Size, Style, Theme, Widget,
    button_width, chip_more_width, draw_label, fit, glyph_side, inside, outline_rect,
    stepper_width, wrap, wrap_hints,
};
