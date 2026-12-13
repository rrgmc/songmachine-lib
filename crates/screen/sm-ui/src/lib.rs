//! SDL3 2D widgets, vector glyphs, triangle batching, color math, theming, and D-pad focus.
//!
//! Text is drawn through [`sm_text`]. Applications pass their own [`Theme`], [`Scale`] (mouse,
//! touch, or TV), hit type `H`, and optional custom [`Picture`] type `P`.

pub mod color;
pub mod glyph;
pub mod popup;
pub mod scroll;
pub mod shapes;
pub mod text_input;
pub mod tooltip;
pub mod widget;

pub use sm_text::{DebugTexts, FontProblem, Text, TextCache, draw_debug_text_scaled};

pub use crate::color::Rgb;
pub use crate::glyph::{Glyph, Grid, Picture};
pub use crate::popup::{PopupItem, PopupPicker};
pub use crate::scroll::{ScrollState, ScrollView, scrollbar_hit_width, scrollbar_width};
pub use crate::shapes::Shapes;
pub use crate::text_input::{
    CARET_BLINK_PERIOD, TextInput, TextInputAction, TextInputEvent, TextInputHost,
};
pub use crate::tooltip::{DEFAULT_TOOLTIP_DELAY, Tooltip, TooltipDelay};
pub use crate::widget::{
    Align, Direction, Kind, Layer, Mode, Scale, SidePanel, Size, Style, Theme, Widget,
    button_width, chip_more_width, draw_label, draw_label_cached, fit, glyph_side, inside,
    outline_rect, slider_step, slider_value_at, stepper_width, wrap, wrap_hints,
};
