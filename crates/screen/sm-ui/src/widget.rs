//! 2D widgets laid out into a [`Layer`]: buttons, switches, segmented choices, steppers, chips,
//! color pickers, and a collapsible [`SidePanel`].
//!
//! Sizes are in points converted to pixels by [`Scale`] (mouse, touch, or TV). Colors come from
//! the [`Theme`] value passed to [`Layer::new`]. Focus for a D-pad is an index over the pressable
//! widgets (`hit.is_some()`), moved by [`Layer::move_focus`].

use sdl3::pixels::Color;
use sdl3::render::{Canvas, FPoint, FRect, RenderTarget, WindowCanvas};
use sm_text::{Text, TextCache};

use crate::color::Rgb;
use crate::glyph::{Glyph, Picture};
use crate::scroll::{frect_to_clip, intersect_clip};
use crate::shapes::{Shapes, fcolor};
use crate::text_input::TextInput;

/// How the user interacts with the screen, determining minimum target sizes and spacing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Mode {
    /// Desktop pointer (mouse/trackpad).
    #[default]
    Mouse,
    /// Touch screen (tablet/phone): targets meet the 44 pt finger floor.
    Touch,
    /// Television / 10-foot UI (D-pad): larger targets and spacing for viewing across a room.
    Tv,
}

/// Points-to-pixels conversion and interaction [`Mode`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Scale {
    /// Pixels per point (the window's display scale, e.g. 2.0 on Retina).
    pub px: f32,
    /// Interaction mode: mouse, touch, or TV.
    pub mode: Mode,
}

impl Default for Scale {
    fn default() -> Self {
        Self {
            px: 1.0,
            mode: Mode::Mouse,
        }
    }
}

impl Scale {
    /// Minimum comfortable mouse target height, in points.
    pub const MOUSE_TARGET: f32 = 30.0;
    /// Minimum reliable finger target height, in points.
    pub const TOUCH_TARGET: f32 = 44.0;
    /// Minimum 10-foot TV target height, in points.
    pub const TV_TARGET: f32 = 56.0;

    /// Creates a scale of `px` pixels per point (clamped to at least 1.0) in `mode`.
    #[must_use]
    pub fn new(px: f32, mode: Mode) -> Self {
        Self {
            px: if px.is_finite() { px.max(1.0) } else { 1.0 },
            mode,
        }
    }

    /// Desktop mouse scale.
    #[must_use]
    pub fn mouse(px: f32) -> Self {
        Self::new(px, Mode::Mouse)
    }

    /// Touch screen scale.
    #[must_use]
    pub fn touch(px: f32) -> Self {
        Self::new(px, Mode::Touch)
    }

    /// Television (10-foot D-pad) scale.
    #[must_use]
    pub fn tv(px: f32) -> Self {
        Self::new(px, Mode::Tv)
    }

    /// Whether this scale is for a touch screen.
    #[must_use]
    pub fn is_touch(&self) -> bool {
        self.mode == Mode::Touch
    }

    /// Whether this scale is for a television.
    #[must_use]
    pub fn is_tv(&self) -> bool {
        self.mode == Mode::Tv
    }

    /// Converts `points` to pixels.
    #[must_use]
    pub fn pt(&self, points: f32) -> f32 {
        points * self.px
    }

    /// Standard pressable target height, in pixels.
    #[must_use]
    pub fn target(&self) -> f32 {
        self.pt(match self.mode {
            Mode::Mouse => Self::MOUSE_TARGET,
            Mode::Touch => Self::TOUCH_TARGET,
            Mode::Tv => Self::TV_TARGET,
        })
    }

    /// Standard spacing between widgets, in pixels.
    #[must_use]
    pub fn gap(&self) -> f32 {
        self.pt(match self.mode {
            Mode::Mouse => 6.0,
            Mode::Touch => 8.0,
            Mode::Tv => 12.0,
        })
    }
}

/// Colors for the widget set, passed into [`Layer::new`] by the application.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Theme {
    /// Behind everything.
    pub stage: Rgb,
    /// A panel, title row, or bottom bar.
    pub panel: Rgb,
    /// A button on a panel or a chosen tab.
    pub raised: Rgb,
    /// Borders, rules, and empty tracks.
    pub line: Rgb,
    /// A selected option in a segmented control.
    pub chosen: Rgb,
    /// Primary text and icons.
    pub ink: Rgb,
    /// Secondary text and buttons at rest.
    pub dim: Rgb,
    /// Accent color for active states and primary actions.
    pub accent: Rgb,
    /// Text and icons drawn over [`Theme::accent`].
    pub on_accent: Rgb,
    /// Notice background.
    pub notice: Rgb,
    /// Notice border.
    pub notice_line: Rgb,
    /// Error / problem highlight.
    pub problem: Rgb,
    /// Focus ring drawn around the D-pad focused widget.
    pub focus: Rgb,
}

impl Theme {
    /// Default dark palette: night stage with quiet panels and an amber accent.
    pub const DARK: Self = Self {
        stage: (16, 18, 24),
        panel: (25, 28, 37),
        raised: (34, 38, 50),
        line: (44, 49, 64),
        chosen: (58, 64, 80),
        ink: (232, 234, 240),
        dim: (141, 147, 163),
        accent: (245, 179, 1),
        on_accent: (17, 17, 17),
        notice: (42, 36, 18),
        notice_line: (92, 74, 18),
        problem: (240, 140, 90),
        focus: (245, 179, 1),
    };
}

impl Default for Theme {
    fn default() -> Self {
        Self::DARK
    }
}

/// Cardinal direction for D-pad focus navigation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    /// Move focus upward.
    Up,
    /// Move focus downward.
    Down,
    /// Move focus left.
    Left,
    /// Move focus right.
    Right,
}

/// How a button looks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Style {
    /// No background until on or hovered.
    Plain,
    /// As [`Style::Plain`], with accent ink and border while on.
    PlainAccent,
    /// As [`Style::PlainAccent`], using a custom tint color while on.
    PlainTint(Rgb),
    /// A rounded pill with a border, lit in the accent while on.
    Chip,
    /// As [`Style::Chip`], reserving [`chip_more_width`] on the right for an overlaid menu button.
    ChipMore,
    /// As [`Style::Chip`], dimmed to indicate an unavailable action.
    ChipDisabled,
    /// A small rounded box, filled in ink while on.
    Mini,
    /// As [`Style::Mini`], barely rounded for grid cells.
    Cell,
    /// A round button on a raised fill.
    Round,
    /// A round button filled in the accent.
    Primary,
    /// One option of a segmented control, filled in `chosen` while selected.
    Segment,
    /// As [`Style::Segment`], filled in a custom color while selected.
    SegmentTint(Rgb),
}

/// Horizontal text alignment inside a rectangle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Align {
    /// At the left.
    Left,
    /// Centered.
    Center,
    /// At the right.
    Right,
}

/// Which size of [`Text`] a label uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Size {
    /// Full size: titles.
    Large,
    /// [`Text::small`]: ordinary labels and buttons.
    Small,
    /// [`Text::tiny`]: compact labels on small buttons.
    Tiny,
}

impl Size {
    fn of(self, text: &Text) -> &Text {
        match self {
            Self::Large => text,
            Self::Small => text.small(),
            Self::Tiny => text.tiny(),
        }
    }
}

/// What a widget shows; `P` is its picture type.
#[derive(Debug, Clone, PartialEq)]
pub enum Kind<P = Glyph> {
    /// A rounded filled rectangle.
    Fill {
        /// Fill color.
        color: Rgb,
        /// Corner radius, in pixels.
        radius: f32,
    },
    /// A rounded outline.
    Outline {
        /// Stroke color.
        color: Rgb,
        /// Corner radius, in pixels.
        radius: f32,
    },
    /// Single-line text truncated with an ellipsis when it overflows.
    Label {
        /// The words.
        text: String,
        /// Which size.
        size: Size,
        /// Text color.
        color: Rgb,
        /// Horizontal alignment.
        align: Align,
    },
    /// A standalone picture.
    Picture {
        /// Which glyph/picture.
        glyph: P,
        /// Color.
        color: Rgb,
    },
    /// A pressable button with a label, a picture, or both.
    Button {
        /// The words; empty for a picture-only button.
        label: String,
        /// Optional picture drawn before the label.
        glyph: Option<P>,
        /// Visual style.
        style: Style,
        /// Whether the button is on/selected.
        on: bool,
    },
    /// An on/off toggle switch.
    Switch {
        /// Whether it is on.
        on: bool,
    },
    /// A solid circle indicator.
    Dot {
        /// Fill color.
        color: Rgb,
    },
    /// Vertical bars standing from the bottom with an optional vertical marker.
    Bars {
        /// Normalized heights in `0.0..=1.0`, left to right.
        heights: Vec<f32>,
        /// Bar color.
        color: Rgb,
        /// Optional marker `(position_0_to_1, color)`.
        mark: Option<(f32, Rgb)>,
    },
    /// A 2D HSV saturation–value picker field with a reticle at `(sat, val)`.
    ColorField {
        /// Hue in `0.0..360.0`.
        hue: f32,
        /// Saturation in `0.0..=1.0`.
        sat: f32,
        /// Value/brightness in `0.0..=1.0`.
        val: f32,
    },
    /// A horizontal rainbow hue bar (`0.0..360.0`) with a circular handle at `hue`.
    HueBar {
        /// Hue in `0.0..360.0`.
        hue: f32,
    },
    /// A single-line editable text field with optional leading picture, placeholder, and caret.
    TextField {
        /// Current text contents.
        text: String,
        /// Dim placeholder shown when `text` is empty.
        placeholder: String,
        /// Cursor byte offset inside `text` (on a UTF-8 char boundary).
        cursor: usize,
        /// Whether the caret is drawn this frame.
        caret_visible: bool,
        /// Whether the field is actively accepting text input.
        active: bool,
        /// Optional leading picture (such as [`Glyph::Magnifier`]).
        leading: Option<P>,
        /// Text size used inside the field.
        size: Size,
        /// Extra right padding reserved for an overlaid clear button, in pixels.
        trailing_pad: f32,
    },
    /// A horizontal slider / seek bar with a track, progress fill, optional highlighted range, and
    /// draggable handle.
    Slider {
        /// Current normalized value in `0.0..=1.0`.
        value: f32,
        /// Optional highlighted range `(start, end)` in `0.0..=1.0` (such as an A–B loop).
        range: Option<(f32, f32)>,
        /// Whether the handle is currently being dragged.
        dragging: bool,
    },
}

/// One widget: bounds, visual kind, and optional hit payload.
#[derive(Debug, Clone, PartialEq)]
pub struct Widget<H, P = Glyph> {
    /// Bounds in pixels.
    pub rect: FRect,
    /// Visual representation.
    pub kind: Kind<P>,
    /// Payload returned when clicked or activated; `None` for non-interactive widgets.
    pub hit: Option<H>,
}

impl<H, P> Widget<H, P> {
    fn center(&self) -> (f32, f32) {
        (
            self.rect.x + self.rect.w / 2.0,
            self.rect.y + self.rect.h / 2.0,
        )
    }
}

/// Widgets laid out in draw order (later widgets draw over earlier ones), with hit testing and
/// D-pad focus navigation.
#[derive(Debug, Clone, PartialEq)]
pub struct Layer<H, P = Glyph> {
    /// The widgets.
    pub widgets: Vec<Widget<H, P>>,
    /// The scale they were laid out at.
    pub scale: Scale,
    /// The color theme used when laying out and drawing widgets.
    pub theme: Theme,
    /// Focused pressable widget index (into widgets with `hit.is_some()`), if D-pad focus is active.
    focus: Option<usize>,
}

/// Whether `(x, y)` lies inside `rect` (half-open on the far edges).
#[must_use]
pub fn inside(rect: FRect, x: f32, y: f32) -> bool {
    x >= rect.x && x < rect.x + rect.w && y >= rect.y && y < rect.y + rect.h
}

/// Width a button needs for `label` and an optional picture at `scale`, in pixels.
#[must_use]
pub fn button_width(text: &Text, scale: Scale, label: &str, has_glyph: bool) -> f32 {
    let pad = scale.pt(12.0);
    let glyph_w = if has_glyph { glyph_side(scale) } else { 0.0 };
    let between = if has_glyph && !label.is_empty() {
        scale.pt(7.0)
    } else {
        0.0
    };
    let label_w = if label.is_empty() {
        0.0
    } else {
        text.small().width(label)
    };
    if label.is_empty() {
        return scale.target();
    }
    pad * 2.0 + glyph_w + between + label_w
}

/// Extra width reserved on the right of a [`Style::ChipMore`] button for its menu picture.
#[must_use]
pub fn chip_more_width(scale: Scale) -> f32 {
    glyph_side(scale) + scale.pt(6.0)
}

/// Standard glyph side length on a button, in pixels.
#[must_use]
pub fn glyph_side(scale: Scale) -> f32 {
    scale.pt(match scale.mode {
        Mode::Mouse | Mode::Touch => 18.0,
        Mode::Tv => 24.0,
    })
}

fn stepper_side(scale: Scale) -> f32 {
    scale.pt(match scale.mode {
        Mode::Mouse => 30.0,
        Mode::Touch => 40.0,
        Mode::Tv => 52.0,
    })
}

const STEPPER_VALUE: f32 = 56.0;

/// Width a [`Layer::stepper`] showing `value` takes, in pixels.
#[must_use]
pub fn stepper_width(scale: Scale, text: &Text, value: &str) -> f32 {
    let value_w = text.small().width(value).max(scale.pt(STEPPER_VALUE));
    stepper_side(scale) * 2.0 + value_w + scale.pt(6.0) * 2.0
}

/// Maps a pointer `x` coordinate inside a slider's `rect` to a normalized value in `0.0..=1.0`.
#[must_use]
pub fn slider_value_at(rect: FRect, x: f32) -> f32 {
    if rect.w <= 0.0 || !x.is_finite() {
        return 0.0;
    }
    ((x - rect.x) / rect.w).clamp(0.0, 1.0)
}

/// Steps a slider `value` (`0.0..=1.0`) by `step` on [`Direction::Left`] or [`Direction::Right`],
/// returning `None` for vertical directions.
#[must_use]
pub fn slider_step(value: f32, direction: Direction, step: f32) -> Option<f32> {
    let step = if step.is_finite() { step.abs() } else { 0.0 };
    let v = if value.is_finite() {
        value.clamp(0.0, 1.0)
    } else {
        0.0
    };
    match direction {
        Direction::Left => Some((v - step).clamp(0.0, 1.0)),
        Direction::Right => Some((v + step).clamp(0.0, 1.0)),
        Direction::Up | Direction::Down => None,
    }
}

impl<H: Copy, P: Picture> Layer<H, P> {
    /// Creates an empty layer at `scale` using `theme`.
    #[must_use]
    pub fn new(scale: Scale, theme: Theme) -> Self {
        Self {
            widgets: Vec::new(),
            scale,
            theme,
            focus: None,
        }
    }

    /// Translates every widget vertically by `dy` pixels.
    pub fn shift(&mut self, dy: f32) {
        for widget in &mut self.widgets {
            widget.rect.y += dy;
        }
    }

    /// Adds a widget.
    pub fn push(&mut self, rect: FRect, kind: Kind<P>, hit: Option<H>) {
        self.widgets.push(Widget { rect, kind, hit });
    }

    /// Adds a pressable button.
    pub fn button(
        &mut self,
        rect: FRect,
        (label, glyph): (&str, Option<P>),
        style: Style,
        on: bool,
        hit: H,
    ) {
        self.push(
            rect,
            Kind::Button {
                label: label.to_owned(),
                glyph,
                style,
                on,
            },
            Some(hit),
        );
    }

    /// Adds a non-interactive label.
    pub fn label(&mut self, rect: FRect, text: &str, size: Size, color: Rgb, align: Align) {
        self.push(
            rect,
            Kind::Label {
                text: text.to_owned(),
                size,
                color,
                align,
            },
            None,
        );
    }

    /// Adds a rounded fill.
    pub fn fill(&mut self, rect: FRect, color: Rgb, radius: f32) {
        self.push(rect, Kind::Fill { color, radius }, None);
    }

    /// Adds a single-line editable text field backed by `input` with `placeholder`, optional
    /// `leading` picture, text `size`, and optional `clear_hit` (which adds a trailing clear
    /// button while non-empty). Returns the inner text area rectangle (for click-to-caret
    /// positioning with [`TextInput::set_cursor_at_x`]).
    #[allow(clippy::too_many_arguments)]
    pub fn text_field(
        &mut self,
        rect: FRect,
        input: &TextInput,
        placeholder: &str,
        leading: Option<P>,
        size: Size,
        hit: H,
        clear_hit: Option<H>,
    ) -> FRect {
        let s = self.scale;
        let show_clear = clear_hit.is_some() && !input.is_empty();
        let clear_side = rect.h.min(s.target());
        let trailing_pad = if show_clear {
            clear_side + s.pt(4.0)
        } else {
            0.0
        };
        self.push(
            rect,
            Kind::TextField {
                text: input.text().to_owned(),
                placeholder: placeholder.to_owned(),
                cursor: input.cursor(),
                caret_visible: input.caret_visible(),
                active: input.is_active(),
                leading,
                size,
                trailing_pad,
            },
            Some(hit),
        );
        if let Some(clear) = clear_hit.filter(|_| show_clear) {
            let inset = (rect.h - clear_side) / 2.0;
            let clear_rect = FRect::new(
                rect.x + rect.w - clear_side - s.pt(2.0),
                rect.y + inset,
                clear_side,
                clear_side,
            );
            self.button(
                clear_rect,
                ("", Some(Glyph::Cross.into())),
                Style::Plain,
                false,
                clear,
            );
        }
        text_field_inner_rect(rect, s, leading.is_some(), trailing_pad)
    }

    /// Adds a horizontal slider / seek bar in `rect` at normalized `value` (`0.0..=1.0`).
    pub fn slider(&mut self, rect: FRect, value: f32, dragging: bool, hit: H) {
        self.slider_with_range(rect, value, None, dragging, hit);
    }

    /// Adds a horizontal slider / seek bar in `rect` with an optional highlighted `range`
    /// `(start, end)` in `0.0..=1.0` (such as an A–B loop).
    pub fn slider_with_range(
        &mut self,
        rect: FRect,
        value: f32,
        range: Option<(f32, f32)>,
        dragging: bool,
        hit: H,
    ) {
        self.push(
            rect,
            Kind::Slider {
                value: if value.is_finite() {
                    value.clamp(0.0, 1.0)
                } else {
                    0.0
                },
                range,
                dragging,
            },
            Some(hit),
        );
    }

    /// Adds an on/off switch at the right of `row`, vertically centered.
    pub fn switch(&mut self, row: FRect, on: bool, hit: H) {
        let (w, h) = self.switch_size();
        let rect = FRect::new(row.x + row.w - w, row.y + (row.h - h) / 2.0, w, h);
        self.push(rect, Kind::Switch { on }, Some(hit));
    }

    /// Switch width and height, in pixels.
    #[must_use]
    pub fn switch_size(&self) -> (f32, f32) {
        let s = self.scale;
        match s.mode {
            Mode::Mouse => (s.pt(42.0), s.pt(24.0)),
            Mode::Touch => (s.pt(51.0), s.pt(31.0)),
            Mode::Tv => (s.pt(60.0), s.pt(36.0)),
        }
    }

    /// Adds a minus / value / plus stepper at the right of `row` and returns its left edge.
    pub fn stepper(&mut self, text: &Text, row: FRect, value: &str, (minus, plus): (H, H)) -> f32 {
        let s = self.scale;
        let side = stepper_side(s);
        let value_w = text.small().width(value).max(s.pt(STEPPER_VALUE));
        let gap = s.pt(6.0);
        let w = side * 2.0 + value_w + gap * 2.0;
        let x = row.x + row.w - w;
        let y = row.y + (row.h - side) / 2.0;
        let rect = |x| FRect::new(x, y, side, side);
        self.button(
            rect(x),
            ("", Some(Glyph::Minus.into())),
            Style::Mini,
            false,
            minus,
        );
        self.label(
            FRect::new(x + side + gap, y, value_w, side),
            value,
            Size::Small,
            self.theme.ink,
            Align::Center,
        );
        self.button(
            rect(x + w - side),
            ("", Some(Glyph::Plus.into())),
            Style::Mini,
            false,
            plus,
        );
        x
    }

    /// Width a segmented choice of text `options` takes, in pixels.
    #[must_use]
    pub fn choice_width(&self, text: &Text, options: &[String]) -> f32 {
        let items: Vec<(&str, Option<P>)> = options.iter().map(|o| (o.as_str(), None)).collect();
        self.segments_width(text, &items)
    }

    /// Width a segmented choice of `items` (label and optional picture) takes, in pixels.
    #[must_use]
    pub fn segments_width(&self, text: &Text, items: &[(&str, Option<P>)]) -> f32 {
        let inner: f32 = items
            .iter()
            .map(|&item| self.segment_need(text, item))
            .sum();
        inner + self.scale.pt(4.0)
    }

    fn segment_need(&self, text: &Text, (label, glyph): (&str, Option<P>)) -> f32 {
        let s = self.scale;
        let pad = s.pt(9.0);
        let words = if label.is_empty() {
            0.0
        } else {
            text.small().width(label)
        };
        let picture = glyph.map_or(0.0, |_| glyph_side(s));
        let between = if glyph.is_some() && !label.is_empty() {
            s.pt(7.0)
        } else {
            0.0
        };
        words + picture + between + 2.0 * pad
    }

    /// Adds a segmented text choice in `rect`; options where `accent(i)` is true use
    /// `self.theme.accent` when selected.
    pub fn choice(
        &mut self,
        text: &Text,
        rect: FRect,
        (options, chosen): (&[String], Option<usize>),
        accent: impl Fn(usize) -> bool,
        hit: impl Fn(usize) -> H,
    ) {
        let items: Vec<(&str, Option<P>)> = options.iter().map(|o| (o.as_str(), None)).collect();
        let accent_color = self.theme.accent;
        let tint = |i| accent(i).then_some(accent_color);
        self.segments(text, rect, (&items, chosen), tint, hit);
    }

    /// Adds a segmented choice of `items` in `rect` with an optional per-option selected tint.
    pub fn segments(
        &mut self,
        text: &Text,
        rect: FRect,
        (items, chosen): (&[(&str, Option<P>)], Option<usize>),
        tint: impl Fn(usize) -> Option<Rgb>,
        hit: impl Fn(usize) -> H,
    ) {
        let s = self.scale;
        let inset = s.pt(2.0);
        let radius = s.pt(8.0);
        self.fill(rect, self.theme.raised, radius);
        let needs: Vec<f32> = items
            .iter()
            .map(|&item| self.segment_need(text, item))
            .collect();
        let total: f32 = needs.iter().sum();
        let room = rect.w - 2.0 * inset;
        let extra = ((room - total) / items.len().max(1) as f32).max(0.0);
        let squeeze = if total > room { room / total } else { 1.0 };
        let mut x = rect.x + inset;
        for (i, (&item, need)) in items.iter().zip(&needs).enumerate() {
            let w = need * squeeze + extra;
            let style = tint(i).map_or(Style::Segment, Style::SegmentTint);
            self.button(
                FRect::new(x, rect.y + inset, w, rect.h - 2.0 * inset),
                item,
                style,
                chosen == Some(i),
                hit(i),
            );
            x += w;
        }
    }

    /// Hit payload of the topmost pressable widget containing `(x, y)`.
    #[must_use]
    pub fn hit(&self, x: f32, y: f32) -> Option<H> {
        self.widgets
            .iter()
            .rev()
            .filter(|w| w.hit.is_some())
            .find(|w| inside(w.rect, x, y))
            .and_then(|w| w.hit)
    }

    /// Whether `(x, y)` lies on any widget (pressable or not).
    #[must_use]
    pub fn covers(&self, x: f32, y: f32) -> bool {
        self.widgets.iter().any(|w| inside(w.rect, x, y))
    }

    /// Number of pressable widgets (`hit.is_some()`) in this layer.
    #[must_use]
    pub fn pressable_count(&self) -> usize {
        self.widgets.iter().filter(|w| w.hit.is_some()).count()
    }

    /// Index of the focused pressable widget, if D-pad focus is active.
    #[must_use]
    pub fn focus(&self) -> Option<usize> {
        self.focus
    }

    /// The currently focused widget, if any.
    #[must_use]
    pub fn focused(&self) -> Option<&Widget<H, P>> {
        let index = self.focus?;
        self.widgets.iter().filter(|w| w.hit.is_some()).nth(index)
    }

    /// Hit payload of the currently focused widget, for D-pad OK / Enter activation.
    #[must_use]
    pub fn activate(&self) -> Option<H> {
        self.focused().and_then(|w| w.hit)
    }

    /// Restores a focus index across layout rebuilds, dropping it if out of range.
    pub fn restore_focus(&mut self, focus: Option<usize>) {
        let count = self.pressable_count();
        self.focus = focus.filter(|&index| index < count);
    }

    /// Clears D-pad focus (for example, when switching back to mouse or touch input).
    pub fn clear_focus(&mut self) {
        self.focus = None;
    }

    /// Moves D-pad focus one step in `direction` over pressable widgets. Returns whether focus
    /// moved.
    ///
    /// When nothing is focused, enters from the edge `direction` came from (pressing `Up` focuses
    /// the bottom-most pressable widget, `Down` the top-most, `Left` the right-most, `Right` the
    /// left-most). Thereafter, picks the nearest pressable widget strictly in `direction`, weighted
    /// `across * 4.0 + along` so same-row/column neighbors beat diagonals. Does not wrap at edges.
    pub fn move_focus(&mut self, direction: Direction) -> bool {
        let centers: Vec<(f32, f32)> = self
            .widgets
            .iter()
            .filter(|w| w.hit.is_some())
            .map(Widget::center)
            .collect();
        if centers.is_empty() {
            self.focus = None;
            return false;
        }
        let Some(current) = self.focus.filter(|&i| i < centers.len()) else {
            let mut best = 0;
            let mut best_value = f32::INFINITY;
            for (index, &(x, y)) in centers.iter().enumerate() {
                let value = match direction {
                    Direction::Up => -y,
                    Direction::Down => y,
                    Direction::Left => -x,
                    Direction::Right => x,
                };
                if value < best_value {
                    best_value = value;
                    best = index;
                }
            }
            self.focus = Some(best);
            return true;
        };

        let (from_x, from_y) = centers[current];
        let mut best: Option<(usize, f32)> = None;
        for (index, &(x, y)) in centers.iter().enumerate() {
            if index == current {
                continue;
            }
            let (along, across) = match direction {
                Direction::Up => (from_y - y, (x - from_x).abs()),
                Direction::Down => (y - from_y, (x - from_x).abs()),
                Direction::Left => (from_x - x, (y - from_y).abs()),
                Direction::Right => (x - from_x, (y - from_y).abs()),
            };
            if along <= 0.0 {
                continue;
            }
            let score = across * 4.0 + along;
            if best.is_none_or(|(_, previous)| score < previous) {
                best = Some((index, score));
            }
        }
        match best {
            Some((index, _)) => {
                self.focus = Some(index);
                true
            }
            None => false,
        }
    }

    /// Draws every widget with `text`; `pointer` highlights the hovered button, and any active
    /// D-pad [`Layer::focus`] draws a focus ring in `self.theme.focus`.
    pub fn draw(
        &self,
        canvas: &mut WindowCanvas,
        text: &Text,
        pointer: Option<(f32, f32)>,
    ) -> Result<(), sdl3::Error> {
        self.draw_with(canvas, text, pointer, draw_words)
    }

    /// Draws every widget with `text` onto any render target using a caller-owned [`TextCache`].
    ///
    /// Does not call [`TextCache::begin_frame`]; the caller advances the cache once per frame.
    pub fn draw_cached<T: RenderTarget, C>(
        &self,
        canvas: &mut Canvas<T>,
        cache: &mut TextCache<C>,
        text: &Text,
        pointer: Option<(f32, f32)>,
    ) -> Result<(), sdl3::Error> {
        self.draw_with(canvas, text, pointer, |canvas, words| {
            draw_words_cached(canvas, cache, words)
        })
    }

    fn draw_with<T: RenderTarget>(
        &self,
        canvas: &mut Canvas<T>,
        text: &Text,
        pointer: Option<(f32, f32)>,
        mut flush_words: impl FnMut(&mut Canvas<T>, &mut Vec<Words<'_>>) -> Result<(), sdl3::Error>,
    ) -> Result<(), sdl3::Error> {
        let over = pointer.and_then(|(x, y)| {
            self.widgets
                .iter()
                .rposition(|w| w.hit.is_some() && inside(w.rect, x, y))
        });
        let focused_widget = self.focus.and_then(|target| {
            self.widgets
                .iter()
                .enumerate()
                .filter(|(_, w)| w.hit.is_some())
                .nth(target)
                .map(|(idx, _)| idx)
        });
        let mut pen = Shapes::default();
        let mut words: Vec<Words<'_>> = Vec::new();
        for (i, widget) in self.widgets.iter().enumerate() {
            let shaped = !matches!(widget.kind, Kind::Label { .. });
            if shaped && words.iter().any(|w| overlaps(w.room, widget.rect)) {
                pen.draw(canvas)?;
                flush_words(canvas, &mut words)?;
            }
            let hover = over == Some(i);
            let focused = focused_widget == Some(i);
            if let Some(w) = widget_shapes(
                &mut pen, text, self.scale, self.theme, widget, hover, focused,
            ) {
                words.push(w);
            }
        }
        pen.draw(canvas)?;
        flush_words(canvas, &mut words)
    }
}

struct Words<'a> {
    font: &'a Text,
    words: &'a str,
    room: FRect,
    color: Rgb,
    align: Align,
    scroll_x: f32,
    clip: Option<FRect>,
}

fn draw_words(canvas: &mut WindowCanvas, words: &mut Vec<Words<'_>>) -> Result<(), sdl3::Error> {
    let drawn = words.iter().try_for_each(|w| {
        if let Some(clip) = w.clip {
            let previous = canvas.clip_rect();
            canvas.set_clip_rect(intersect_clip(previous, frect_to_clip(clip)));
            let y = w.room.y + (w.room.h - w.font.line_height()) / 2.0;
            let res = w.font.draw(
                canvas,
                w.words,
                w.room.x - w.scroll_x,
                y,
                Color::RGB(w.color.0, w.color.1, w.color.2),
            );
            canvas.set_clip_rect(previous);
            res
        } else {
            draw_label(canvas, w.font, w.words, w.room, w.color, w.align)
        }
    });
    words.clear();
    drawn
}

fn draw_words_cached<T: RenderTarget, C>(
    canvas: &mut Canvas<T>,
    cache: &mut TextCache<C>,
    words: &mut Vec<Words<'_>>,
) -> Result<(), sdl3::Error> {
    let drawn = words.iter().try_for_each(|w| {
        if let Some(clip) = w.clip {
            let previous = canvas.clip_rect();
            canvas.set_clip_rect(intersect_clip(previous, frect_to_clip(clip)));
            let y = w.room.y + (w.room.h - w.font.line_height()) / 2.0;
            let res = w.font.draw_cached(
                canvas,
                cache,
                w.words,
                w.room.x - w.scroll_x,
                y,
                Color::RGB(w.color.0, w.color.1, w.color.2),
            );
            canvas.set_clip_rect(previous);
            res
        } else {
            draw_label_cached(canvas, cache, w.font, w.words, w.room, w.color, w.align)
        }
    });
    words.clear();
    drawn
}

fn overlaps(a: FRect, b: FRect) -> bool {
    a.x < b.x + b.w && b.x < a.x + a.w && a.y < b.y + b.h && b.y < a.y + a.h
}

fn focus_ring_width(scale: Scale) -> f32 {
    scale.pt(if scale.is_tv() { 3.0 } else { 2.0 })
}

fn button_radius(style: Style, scale: Scale, r: FRect) -> f32 {
    match style {
        Style::Round | Style::Primary => r.h.min(r.w) / 2.0,
        Style::Chip | Style::ChipMore | Style::ChipDisabled => r.h / 2.0,
        Style::Mini | Style::Segment | Style::SegmentTint(_) => scale.pt(7.0),
        Style::Cell => scale.pt(3.0),
        Style::Plain | Style::PlainAccent | Style::PlainTint(_) => scale.pt(8.0),
    }
}

fn widget_shapes<'a, H, P: Picture>(
    pen: &mut Shapes,
    text: &'a Text,
    scale: Scale,
    theme: Theme,
    widget: &'a Widget<H, P>,
    hover: bool,
    focused: bool,
) -> Option<Words<'a>> {
    let r = widget.rect;
    match &widget.kind {
        Kind::Fill { color, radius } => pen.rounded(r, *radius, *color),
        Kind::Outline { color, radius } => {
            pen.rounded_outline(r, *radius, scale.pt(1.0), *color);
        }
        Kind::Label {
            text: words,
            size,
            color,
            align,
        } => {
            return Some(Words {
                font: size.of(text),
                words,
                room: r,
                color: *color,
                align: *align,
                scroll_x: 0.0,
                clip: None,
            });
        }
        Kind::Picture { glyph, color } => {
            let side = r.w.min(r.h);
            let square = FRect::new(
                r.x + (r.w - side) / 2.0,
                r.y + (r.h - side) / 2.0,
                side,
                side,
            );
            glyph.draw(pen, square, *color);
            if focused {
                pen.rounded_outline(r, scale.pt(6.0), focus_ring_width(scale), theme.focus);
            }
        }
        Kind::Button {
            label,
            glyph,
            style,
            on,
        } => {
            return button_shapes(
                pen,
                text,
                scale,
                theme,
                r,
                (label, *glyph),
                *style,
                (*on, hover, focused),
            );
        }
        Kind::Switch { on } => {
            let track = if *on { theme.accent } else { theme.line };
            pen.rounded(r, r.h / 2.0, track);
            let inset = scale.pt(3.0);
            let knob = r.h - 2.0 * inset;
            let x = if *on {
                r.x + r.w - inset - knob
            } else {
                r.x + inset
            };
            pen.circle(
                (x + knob / 2.0, r.y + r.h / 2.0),
                knob / 2.0,
                (255, 255, 255),
            );
            if focused {
                pen.rounded_outline(r, r.h / 2.0, focus_ring_width(scale), theme.focus);
            }
        }
        Kind::Dot { color } => {
            pen.circle(
                (r.x + r.w / 2.0, r.y + r.h / 2.0),
                r.w.min(r.h) / 2.0,
                *color,
            );
        }
        Kind::Bars {
            heights,
            color,
            mark,
        } => {
            bars_shapes(pen, r, heights, *color, *mark);
            if focused {
                pen.rounded_outline(r, scale.pt(2.0), focus_ring_width(scale), theme.focus);
            }
        }
        Kind::ColorField { hue, sat, val } => {
            draw_color_field(pen, scale, theme, r, *hue, *sat, *val);
            if focused {
                pen.rounded_outline(r, scale.pt(2.0), focus_ring_width(scale), theme.focus);
            }
        }
        Kind::HueBar { hue } => {
            draw_hue_bar(pen, scale, theme, r, *hue);
            if focused {
                pen.rounded_outline(r, scale.pt(2.0), focus_ring_width(scale), theme.focus);
            }
        }
        Kind::TextField {
            text: value,
            placeholder,
            cursor,
            caret_visible,
            active,
            leading,
            size,
            trailing_pad,
        } => {
            return text_field_shapes(
                pen,
                text,
                scale,
                theme,
                r,
                (value, placeholder, *cursor, *caret_visible, *active),
                (*leading, *size, *trailing_pad),
                (hover, focused),
            );
        }
        Kind::Slider {
            value,
            range,
            dragging,
        } => {
            slider_shapes(
                pen,
                scale,
                theme,
                r,
                (*value, *range, *dragging),
                (hover, focused),
            );
        }
    }
    None
}

fn text_field_inner_rect(r: FRect, scale: Scale, has_leading: bool, trailing_pad: f32) -> FRect {
    let pad = scale.pt(10.0);
    let left_extra = if has_leading {
        glyph_side(scale) + scale.pt(8.0)
    } else {
        0.0
    };
    let x = r.x + pad + left_extra;
    let right = (r.x + r.w - pad - trailing_pad).max(x);
    FRect::new(x, r.y, right - x, r.h)
}

#[allow(clippy::too_many_arguments)]
fn text_field_shapes<'a, P: Picture>(
    pen: &mut Shapes,
    text: &'a Text,
    scale: Scale,
    theme: Theme,
    r: FRect,
    (value, placeholder, cursor, caret_visible, active): (&'a str, &'a str, usize, bool, bool),
    (leading, size, trailing_pad): (Option<P>, Size, f32),
    (hover, focused): (bool, bool),
) -> Option<Words<'a>> {
    let radius = scale.pt(10.0).min(r.h / 2.0);
    pen.rounded(r, radius, theme.raised);
    if focused {
        pen.rounded_outline(r, radius, focus_ring_width(scale), theme.focus);
    } else if active {
        pen.rounded_outline(r, radius, scale.pt(1.5), theme.accent);
    } else {
        let edge = if hover { theme.dim } else { theme.line };
        pen.rounded_outline(r, radius, scale.pt(1.0), edge);
    }

    let pad = scale.pt(10.0);
    if let Some(glyph) = leading {
        let side = glyph_side(scale).min(r.h * 0.65);
        let glyph_rect = FRect::new(r.x + pad, r.y + (r.h - side) / 2.0, side, side);
        glyph.draw(pen, glyph_rect, if active { theme.ink } else { theme.dim });
    }

    let inner = text_field_inner_rect(r, scale, leading.is_some(), trailing_pad);
    let font = size.of(text);
    let caret_w = scale.pt(2.0).max(1.0);
    let caret_h = font.line_height().min((r.h - scale.pt(6.0)).max(1.0));
    let caret_y = r.y + (r.h - caret_h) / 2.0;

    let clamped_cursor = if cursor <= value.len() && value.is_char_boundary(cursor) {
        cursor
    } else {
        value.len()
    };
    let caret_px = font.width(&value[..clamped_cursor]);
    let scroll_x = if inner.w > caret_w && caret_px > inner.w - caret_w {
        caret_px - (inner.w - caret_w)
    } else {
        0.0
    };

    if caret_visible && inner.w > 0.0 {
        let cx = (inner.x + caret_px - scroll_x)
            .clamp(inner.x, (inner.x + inner.w - caret_w).max(inner.x));
        pen.rect(FRect::new(cx, caret_y, caret_w, caret_h), theme.accent);
    }

    if value.is_empty() {
        (!placeholder.is_empty()).then_some(Words {
            font,
            words: placeholder,
            room: inner,
            color: theme.dim,
            align: Align::Left,
            scroll_x: 0.0,
            clip: None,
        })
    } else {
        Some(Words {
            font,
            words: value,
            room: inner,
            color: theme.ink,
            align: Align::Left,
            scroll_x,
            clip: Some(inner),
        })
    }
}

fn slider_shapes(
    pen: &mut Shapes,
    scale: Scale,
    theme: Theme,
    r: FRect,
    (value, range, dragging): (f32, Option<(f32, f32)>, bool),
    (hover, focused): (bool, bool),
) {
    let mid_y = r.y + r.h / 2.0;
    let track_h = scale.pt(match scale.mode {
        Mode::Mouse | Mode::Touch => 4.0,
        Mode::Tv => 6.0,
    });
    let track = FRect::new(r.x, mid_y - track_h / 2.0, r.w, track_h);
    pen.rounded(track, track_h / 2.0, theme.line);

    if let Some((a, b)) = range {
        let lo = a.min(b).clamp(0.0, 1.0);
        let hi = a.max(b).clamp(0.0, 1.0);
        let band_h = scale.pt(12.0).min(r.h);
        let x0 = r.x + lo * r.w;
        let x1 = (r.x + hi * r.w).max(x0 + scale.pt(2.0));
        let band = FRect::new(x0, mid_y - band_h / 2.0, (x1 - x0).min(r.w), band_h);
        let fill = crate::color::mix(theme.accent, theme.panel, 0.72);
        let edge = crate::color::mix(theme.accent, theme.panel, 0.35);
        pen.rounded(band, scale.pt(3.0), fill);
        pen.rounded_outline(band, scale.pt(3.0), scale.pt(1.0), edge);
    }

    let val = value.clamp(0.0, 1.0);
    let knob_x = r.x + val * r.w;
    if knob_x > track.x {
        pen.rounded(
            FRect::new(track.x, track.y, knob_x - track.x, track.h),
            track_h / 2.0,
            theme.accent,
        );
    }

    let base_r = scale.pt(match scale.mode {
        Mode::Mouse => 7.0,
        Mode::Touch => 9.0,
        Mode::Tv => 11.0,
    });
    let lit = hover || focused || dragging;
    let knob_r = if lit { base_r + scale.pt(1.5) } else { base_r };
    let knob_color = if dragging || focused {
        theme.accent
    } else {
        theme.ink
    };
    pen.circle((knob_x, mid_y), knob_r, knob_color);

    if focused {
        pen.rounded_outline(r, scale.pt(6.0), focus_ring_width(scale), theme.focus);
    }
}

fn draw_color_field(
    pen: &mut Shapes,
    scale: Scale,
    theme: Theme,
    r: FRect,
    hue: f32,
    sat: f32,
    val: f32,
) {
    const STEPS: usize = 8;
    for row in 0..STEPS {
        let v0 = 1.0 - row as f32 / STEPS as f32;
        let v1 = 1.0 - (row + 1) as f32 / STEPS as f32;
        let y0 = r.y + row as f32 / STEPS as f32 * r.h;
        let y1 = r.y + (row + 1) as f32 / STEPS as f32 * r.h;
        for col in 0..STEPS {
            let s0 = col as f32 / STEPS as f32;
            let s1 = (col + 1) as f32 / STEPS as f32;
            let x0 = r.x + s0 * r.w;
            let x1 = r.x + s1 * r.w;
            let c00 = fcolor(crate::color::hsv_to_rgb(hue, s0, v0));
            let c10 = fcolor(crate::color::hsv_to_rgb(hue, s1, v0));
            let c11 = fcolor(crate::color::hsv_to_rgb(hue, s1, v1));
            let c01 = fcolor(crate::color::hsv_to_rgb(hue, s0, v1));
            pen.quad_gradient(
                [
                    FPoint::new(x0, y0),
                    FPoint::new(x1, y0),
                    FPoint::new(x1, y1),
                    FPoint::new(x0, y1),
                ],
                [c00, c10, c11, c01],
            );
        }
    }
    pen.rounded_outline(r, scale.pt(2.0), scale.pt(1.0), theme.line);
    let cx = r.x + sat.clamp(0.0, 1.0) * r.w;
    let cy = r.y + (1.0 - val.clamp(0.0, 1.0)) * r.h;
    let picked = crate::color::hsv_to_rgb(hue, sat, val);
    pen.circle((cx, cy), scale.pt(7.0), (20, 20, 24));
    pen.circle((cx, cy), scale.pt(5.5), (255, 255, 255));
    pen.circle((cx, cy), scale.pt(3.8), picked);
}

fn draw_hue_bar(pen: &mut Shapes, scale: Scale, theme: Theme, r: FRect, hue: f32) {
    const STOPS: [Rgb; 7] = [
        (255, 0, 0),
        (255, 255, 0),
        (0, 255, 0),
        (0, 255, 255),
        (0, 0, 255),
        (255, 0, 255),
        (255, 0, 0),
    ];
    let seg_w = r.w / 6.0;
    for i in 0..6 {
        let x0 = r.x + i as f32 * seg_w;
        let x1 = r.x + (i + 1) as f32 * seg_w;
        let left = fcolor(STOPS[i]);
        let right = fcolor(STOPS[i + 1]);
        pen.quad_gradient(
            [
                FPoint::new(x0, r.y),
                FPoint::new(x1, r.y),
                FPoint::new(x1, r.y + r.h),
                FPoint::new(x0, r.y + r.h),
            ],
            [left, right, right, left],
        );
    }
    pen.rounded_outline(r, scale.pt(2.0), scale.pt(1.0), theme.line);
    let t = (hue.rem_euclid(360.0) / 360.0).clamp(0.0, 1.0);
    let cx = r.x + t * r.w;
    let cy = r.y + r.h / 2.0;
    let pure = crate::color::hsv_to_rgb(hue, 1.0, 1.0);
    let radius = (r.h * 0.5).max(scale.pt(7.0));
    pen.circle((cx, cy), radius + scale.pt(1.5), (20, 20, 24));
    pen.circle((cx, cy), radius, (255, 255, 255));
    pen.circle((cx, cy), (radius - scale.pt(2.0)).max(scale.pt(2.0)), pure);
}

fn bars_shapes(pen: &mut Shapes, r: FRect, heights: &[f32], color: Rgb, mark: Option<(f32, Rgb)>) {
    let bin_w = r.w / heights.len().max(1) as f32;
    for (at, height) in heights.iter().copied().enumerate() {
        if height <= 0.0 {
            continue;
        }
        let x = (r.x + at as f32 * bin_w).round();
        let w = (r.x + (at + 1) as f32 * bin_w).round() - x;
        let h = (r.h * height.min(1.0)).round().max(1.0);
        pen.rect(FRect::new(x, r.y + r.h - h, w, h), color);
    }
    if let Some((at, ink)) = mark {
        let x = r.x + at.clamp(0.0, 1.0) * (r.w - 1.0);
        pen.rect(FRect::new(x, r.y, 1.5, r.h), ink);
    }
}

#[allow(clippy::too_many_arguments)]
fn button_shapes<'a, P: Picture>(
    pen: &mut Shapes,
    text: &'a Text,
    scale: Scale,
    theme: Theme,
    r: FRect,
    (label, glyph): (&'a str, Option<P>),
    style: Style,
    (on, hover, focused): (bool, bool, bool),
) -> Option<Words<'a>> {
    let radius = button_radius(style, scale, r);
    let lit = hover || focused;
    let lift = |c: Rgb| {
        if lit { crate::color::tint(c, 0.08) } else { c }
    };
    let (fill, ink, edge) = match (style, on) {
        (Style::Plain, true) => (Some(theme.raised), theme.ink, None),
        (Style::PlainAccent, true) => (Some(theme.raised), theme.accent, Some(theme.accent)),
        (Style::PlainTint(tint), true) => (Some(theme.raised), tint, Some(tint)),
        (Style::Plain | Style::PlainAccent | Style::PlainTint(_), false) => (
            lit.then_some(theme.raised),
            if lit { theme.ink } else { theme.dim },
            None,
        ),
        (Style::Chip | Style::ChipMore, true) => {
            (Some(lift(theme.raised)), theme.accent, Some(theme.accent))
        }
        (Style::Chip | Style::ChipMore, false) => {
            (Some(lift(theme.raised)), theme.ink, Some(theme.line))
        }
        (Style::ChipDisabled, _) => (None, theme.line, Some(theme.line)),
        (Style::Mini | Style::Cell, true) => (Some(theme.ink), theme.on_accent, Some(theme.ink)),
        (Style::Mini | Style::Cell, false) => {
            (lit.then_some(theme.raised), theme.dim, Some(theme.line))
        }
        (Style::Round, _) => (Some(lift(theme.raised)), theme.ink, None),
        (Style::Primary, _) => (Some(lift(theme.accent)), theme.on_accent, None),
        (Style::Segment, true) => (Some(theme.chosen), theme.ink, None),
        (Style::SegmentTint(color), true) => (Some(color), crate::color::text_on(color), None),
        (Style::Segment | Style::SegmentTint(_), false) => (
            lit.then_some(theme.chosen),
            if lit { theme.ink } else { theme.dim },
            None,
        ),
    };
    if let Some(fill) = fill {
        pen.rounded(r, radius, fill);
    }
    if focused {
        pen.rounded_outline(r, radius, focus_ring_width(scale), theme.focus);
    } else if let Some(edge) = edge {
        pen.rounded_outline(r, radius, scale.pt(1.0), edge);
    }
    let small = text.small();
    let side = if style == Style::Primary {
        (r.h * 0.42).min(glyph_side(scale) * 1.2)
    } else {
        glyph_side(scale).min(r.h * if label.is_empty() { 0.8 } else { 0.6 })
    };
    let between = scale.pt(7.0);
    let label_w = small.width(label);
    let content = glyph.map_or(0.0, |_| side)
        + if glyph.is_some() && !label.is_empty() {
            between
        } else {
            0.0
        }
        + label_w;
    let pad = scale.pt(6.0);
    let face = match style {
        Style::ChipMore => FRect::new(r.x, r.y, (r.w - chip_more_width(scale)).max(0.0), r.h),
        _ => r,
    };
    let mut x = content_x(face, content, pad, label.is_empty());
    if let Some(glyph) = glyph {
        glyph.draw(
            pen,
            FRect::new(x, r.y + (r.h - side) / 2.0, side, side),
            ink,
        );
        x += side + between;
    }
    (!label.is_empty()).then(|| Words {
        font: small,
        words: label,
        room: FRect::new(x, r.y, (face.x + face.w - pad - x).max(0.0), r.h),
        color: ink,
        align: Align::Left,
        scroll_x: 0.0,
        clip: None,
    })
}

fn content_x(r: FRect, content: f32, pad: f32, picture_alone: bool) -> f32 {
    let centered = r.x + (r.w - content) / 2.0;
    if picture_alone {
        centered
    } else {
        centered.max(r.x + pad)
    }
}

/// Draws `words` in `font` on one line inside `r`, vertically centered, truncated with an ellipsis
/// if it does not fit.
pub fn draw_label(
    canvas: &mut WindowCanvas,
    font: &Text,
    words: &str,
    r: FRect,
    color: Rgb,
    align: Align,
) -> Result<(), sdl3::Error> {
    let shown = fit(font, words, r.w);
    let w = font.width(&shown);
    let x = match align {
        Align::Left => r.x,
        Align::Center => r.x + (r.w - w) / 2.0,
        Align::Right => r.x + r.w - w,
    };
    let y = r.y + (r.h - font.line_height()) / 2.0;
    font.draw(canvas, &shown, x, y, Color::RGB(color.0, color.1, color.2))
}

/// Draws `words` in `font` on one line inside `r` onto any render target using a caller-owned
/// [`TextCache`].
#[allow(clippy::too_many_arguments)]
pub fn draw_label_cached<T: RenderTarget, C>(
    canvas: &mut Canvas<T>,
    cache: &mut TextCache<C>,
    font: &Text,
    words: &str,
    r: FRect,
    color: Rgb,
    align: Align,
) -> Result<(), sdl3::Error> {
    let shown = fit(font, words, r.w);
    let w = font.width(&shown);
    let x = match align {
        Align::Left => r.x,
        Align::Center => r.x + (r.w - w) / 2.0,
        Align::Right => r.x + r.w - w,
    };
    let y = r.y + (r.h - font.line_height()) / 2.0;
    font.draw_cached(
        canvas,
        cache,
        &shown,
        x,
        y,
        Color::RGB(color.0, color.1, color.2),
    )
}

/// How far, in pixels, words may exceed the room [`fit`] is given and still count as fitting.
///
/// Rectangles are computed in `f32` from positions that can be thousands of pixels out, so a room
/// sized to exactly a word's width comes back a float hair narrower (23.99994 for 24). Half a
/// pixel is below anything a screen can show.
const FIT_SLACK: f32 = 0.5;

/// Truncates `words` with an ellipsis to fit `width` in `font`, or returns `words` whole if it
/// already fits, within half a pixel.
///
/// A non-empty word never vanishes when cutting it would not save room: if even its first
/// character plus the ellipsis is no narrower than the whole word, the word is returned whole.
/// Only a word wider than its shortest cut, in a room too narrow for that cut, comes back empty.
#[must_use]
pub fn fit(font: &Text, words: &str, width: f32) -> String {
    let room = width + FIT_SLACK;
    let whole = font.width(words);
    if whole <= room {
        return words.to_owned();
    }
    let ellipsis = if font.turns() { "\u{2026}" } else { "..." };
    let chars: Vec<char> = words.chars().collect();
    let (mut lo, mut hi) = (0, chars.len());
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        let tried: String = chars[..mid].iter().collect::<String>() + ellipsis;
        if font.width(&tried) <= room {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    if lo == 0 {
        let shortest: String = chars.iter().take(1).collect::<String>() + ellipsis;
        if whole <= font.width(&shortest) {
            return words.to_owned();
        }
        return String::new();
    }
    chars[..lo].iter().collect::<String>().trim_end().to_owned() + ellipsis
}

/// Wraps `words` onto lines that each fit `width` in `font`, breaking overlong words at character
/// boundaries.
#[must_use]
pub fn wrap(font: &Text, words: &str, width: f32) -> Vec<String> {
    let mut lines = Vec::new();
    let mut line = String::new();
    for word in words.split_whitespace() {
        let joined = if line.is_empty() {
            word.to_owned()
        } else {
            format!("{line} {word}")
        };
        if font.width(&joined) <= width {
            line = joined;
            continue;
        }
        if !line.is_empty() {
            lines.push(std::mem::take(&mut line));
        }
        let mut rest = word;
        while rest.chars().nth(1).is_some() && font.width(rest) > width {
            let chars: Vec<(usize, char)> = rest.char_indices().collect();
            let fits = (1..chars.len())
                .rev()
                .find(|&n| font.width(&rest[..chars[n].0]) <= width)
                .unwrap_or(1);
            let cut = chars[fits].0;
            lines.push(rest[..cut].to_owned());
            rest = &rest[cut..];
        }
        line = rest.to_owned();
    }
    if !line.is_empty() {
        lines.push(line);
    }
    lines
}

/// Wraps a row of hints separated by two or more spaces onto lines that fit `width` in `font`,
/// breaking only between hints.
#[must_use]
pub fn wrap_hints(font: &Text, hints: &str, width: f32) -> Vec<String> {
    let mut lines = Vec::new();
    let mut line = String::new();
    let mut rest = hints.trim();
    while !rest.is_empty() {
        let end = rest.find("  ").unwrap_or(rest.len());
        let hint = &rest[..end];
        let after = &rest[end..];
        let next = after.trim_start();
        let gap = &after[..after.len() - next.len()];
        let joined = format!("{line}{hint}");
        if line.is_empty() || font.width(&joined) <= width {
            line = joined;
        } else {
            lines.push(fit(font, line.trim_end(), width));
            line = hint.to_owned();
        }
        line.push_str(gap);
        rest = next;
    }
    if !line.is_empty() {
        lines.push(fit(font, line.trim_end(), width));
    }
    lines
}

/// Fills a one-pixel outline just inside `r` using filled rectangles (staying in the triangle
/// batch instead of switching to line primitives).
pub fn outline_rect<T: RenderTarget>(canvas: &mut Canvas<T>, r: FRect) -> Result<(), sdl3::Error> {
    if r.w <= 2.0 || r.h <= 2.0 {
        return canvas.fill_rect(r);
    }
    canvas.fill_rects(&[
        FRect::new(r.x, r.y, r.w, 1.0),
        FRect::new(r.x, r.y + r.h - 1.0, r.w, 1.0),
        FRect::new(r.x, r.y + 1.0, 1.0, r.h - 2.0),
        FRect::new(r.x + r.w - 1.0, r.y + 1.0, 1.0, r.h - 2.0),
    ])
}

/// A panel opening at the side of the window: outer bounds, header, and body area.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SidePanel {
    /// Whole panel bounds, in pixels.
    pub rect: FRect,
    /// Header area (title at left, buttons at right).
    pub header: FRect,
    /// Content area under the header, inside padding.
    pub body: FRect,
    /// Whether the panel overlays content beside it (drawn with a shadow).
    pub over: bool,
    /// Whether the panel stops above the bottom of the area as a rounded card.
    pub card: bool,
}

impl SidePanel {
    /// Places a panel `width` pixels wide at the right edge of `area`.
    #[must_use]
    pub fn at_right(area: FRect, width: f32, scale: Scale, over: bool) -> Self {
        let width = width.min(area.w);
        let rect = FRect::new(area.x + area.w - width, area.y, width, area.h);
        let pad = scale.pt(14.0);
        let header_h = scale.target();
        let header = FRect::new(
            rect.x + pad,
            rect.y + pad / 2.0,
            rect.w - 2.0 * pad,
            header_h,
        );
        let top = header.y + header.h + scale.pt(6.0);
        let body = FRect::new(
            rect.x + pad,
            top,
            rect.w - 2.0 * pad,
            (rect.y + rect.h - pad - top).max(0.0),
        );
        Self {
            rect,
            header,
            body,
            over,
            card: false,
        }
    }

    /// Shrinks an overlaid panel to fit `content_h` when shorter than its body, turning it into a
    /// rounded card.
    #[must_use]
    pub fn fit(self, content_h: f32, scale: Scale) -> Self {
        if !self.over || content_h >= self.body.h {
            return self;
        }
        let content_h = content_h.max(0.0);
        let bottom = self.body.y + content_h + scale.pt(14.0);
        Self {
            rect: FRect::new(self.rect.x, self.rect.y, self.rect.w, bottom - self.rect.y),
            body: FRect::new(self.body.x, self.body.y, self.body.w, content_h),
            card: true,
            ..self
        }
    }

    fn card_fill<H: Copy, P: Picture>(
        &self,
        layer: &mut Layer<H, P>,
        rect: FRect,
        color: Rgb,
        radius: f32,
    ) {
        if !self.card {
            layer.fill(rect, color, 0.0);
            return;
        }
        let r = radius.min(rect.h / 2.0).min(rect.w / 2.0);
        layer.fill(rect, color, r);
        layer.fill(FRect::new(rect.x, rect.y, rect.w, rect.h - r), color, 0.0);
        layer.fill(
            FRect::new(rect.x + r, rect.y, rect.w - r, rect.h),
            color,
            0.0,
        );
    }

    /// Lays out the panel's shadow, border, background, and title into `layer` using `layer.theme`.
    pub fn lay_out<H: Copy, P: Picture>(&self, layer: &mut Layer<H, P>, title: &str, title_w: f32) {
        let s = layer.scale;
        let theme = layer.theme;
        let radius = s.pt(12.0);
        let rect = self.rect;
        if self.over {
            for i in (1..=4).rev() {
                let step = s.pt(5.0) * i as f32;
                let shade = 1 + i * 3;
                let below = if self.card { step } else { 0.0 };
                self.card_fill(
                    layer,
                    FRect::new(rect.x - step, rect.y, rect.w + step, rect.h + below),
                    (shade as u8, shade as u8, (shade + 4) as u8),
                    radius + step,
                );
            }
        }
        let line = s.pt(1.0);
        let below = if self.card { line } else { 0.0 };
        self.card_fill(
            layer,
            FRect::new(rect.x - line, rect.y, rect.w + line, rect.h + below),
            theme.line,
            radius + line,
        );
        self.card_fill(layer, rect, theme.panel, radius);
        layer.label(
            FRect::new(self.header.x, self.header.y, title_w, self.header.h),
            title,
            Size::Large,
            theme.ink,
            Align::Left,
        );
    }

    /// Gap between header icon buttons (tighter on touch where each target is already 44 pt wide).
    #[must_use]
    pub fn button_gap(scale: Scale) -> f32 {
        if scale.is_touch() {
            scale.pt(2.0)
        } else {
            scale.gap()
        }
    }

    /// Lays out the header's pin button ending a gap before `right`, returning its left edge.
    pub fn pin<H: Copy, P: Picture>(
        &self,
        layer: &mut Layer<H, P>,
        text: &Text,
        label: &str,
        right: f32,
        hit: H,
    ) -> f32 {
        let s = layer.scale;
        let w = button_width(text, s, label, true);
        let x = right - s.gap() - w;
        layer.button(
            FRect::new(x, self.header.y, w, s.target()),
            (label, Some(Glyph::Pin.into())),
            Style::Chip,
            !self.over,
            hit,
        );
        x
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Hit {
        A,
        B,
        C,
        D,
        Option(usize),
    }

    #[test]
    fn a_picture_alone_stays_centered_in_a_button_too_small_to_pad_it() {
        let r = FRect::new(100.0, 0.0, 22.0, 22.0);
        let (content, pad) = (17.6, 6.0);
        let x = content_x(r, content, pad, true);
        assert!((x - (r.x + (r.w - content) / 2.0)).abs() < 0.01);
        assert!(x + content <= r.x + r.w + 0.01);
        let x = content_x(r, 40.0, pad, false);
        assert!((x - (r.x + pad)).abs() < 0.01);
        let x = content_x(r, 4.0, pad, false);
        assert!((x - (r.x + 9.0)).abs() < 0.01);
    }

    #[test]
    fn wrapped_words_keep_every_word_on_lines_that_fit() {
        let font = Text::debug();
        let words = "Downloading sound bank archive: 25% of 200 MB";
        let width = font.width("Downloading sound bank");
        let lines = wrap(&font, words, width);
        assert!(lines.len() > 1, "{lines:?}");
        assert!(lines.iter().all(|l| font.width(l) <= width), "{lines:?}");
        assert_eq!(lines.join(" "), words);
        assert_eq!(wrap(&font, "No songs yet", 1000.0), vec!["No songs yet"]);
        assert!(wrap(&font, "  ", 1000.0).is_empty());
    }

    #[test]
    fn hints_wrap_between_two_hints_never_inside_one() {
        let font = Text::debug();
        let hints = "18 songs    Enter play  Ctrl+Shift+O a folder  Esc quit  Ctrl+L language";
        let width = font.width("18 songs    Enter play  Ctrl+Shift");
        let lines = wrap_hints(&font, hints, width);
        assert_eq!(
            lines,
            [
                "18 songs    Enter play",
                "Ctrl+Shift+O a folder  Esc quit",
                "Ctrl+L language"
            ]
        );
        assert!(lines.iter().all(|l| font.width(l) <= width), "{lines:?}");
        assert_eq!(wrap_hints(&font, hints, 10_000.0), [hints]);
        assert!(wrap_hints(&font, "   ", 1000.0).is_empty());
    }

    #[test]
    fn a_word_wider_than_a_line_is_broken_where_the_line_ends() {
        let font = Text::debug();
        let path = "D:/tunes/packages/collection/sub";
        let width = font.width("D:/tunes/pack");
        let lines = wrap(&font, &format!("put packages in {path}, or"), width);
        assert!(lines.iter().all(|l| font.width(l) <= width), "{lines:?}");
        assert_eq!(
            lines.concat().replace(' ', ""),
            format!("putpackagesin{path},or")
        );
        assert_eq!(wrap(&font, "ab", 1.0), vec!["a", "b"]);
    }

    #[test]
    fn scale_targets_grow_from_mouse_to_touch_to_tv() {
        let mouse = Scale::mouse(2.0);
        let touch = Scale::touch(2.0);
        let tv = Scale::tv(2.0);
        assert!((mouse.pt(10.0) - 20.0).abs() < f32::EPSILON);
        assert!((Scale::mouse(0.5).px - 1.0).abs() < f32::EPSILON);
        assert!((Scale::mouse(f32::NAN).px - 1.0).abs() < f32::EPSILON);
        assert!(mouse.target() < touch.target());
        assert!(touch.target() < tv.target());
        assert!(mouse.gap() < touch.gap());
        assert!(touch.gap() < tv.gap());
        assert!(touch.is_touch() && !tv.is_touch());
        assert!(tv.is_tv() && !touch.is_tv());
    }

    #[test]
    fn a_touch_screen_presses_nothing_smaller_than_the_touch_target() {
        let touch = Scale::touch(2.0);
        assert!((touch.target() - 88.0).abs() < f32::EPSILON);
        let text = Text::debug();
        let mut layer: Layer<Hit> = Layer::new(touch, Theme::DARK);
        layer.stepper(
            &text,
            FRect::new(0.0, 0.0, 600.0, 88.0),
            "100%",
            (Hit::A, Hit::B),
        );
        for widget in layer.widgets.iter().filter(|w| w.hit.is_some()) {
            assert!(widget.rect.h >= touch.pt(40.0), "{widget:?}");
        }
    }

    #[test]
    fn a_click_finds_the_topmost_widget_that_takes_it() {
        let mut layer: Layer<Hit> = Layer::new(Scale::default(), Theme::DARK);
        layer.button(
            FRect::new(0.0, 0.0, 100.0, 30.0),
            ("A", None),
            Style::Chip,
            false,
            Hit::A,
        );
        layer.button(
            FRect::new(50.0, 0.0, 100.0, 30.0),
            ("B", None),
            Style::Chip,
            false,
            Hit::B,
        );
        layer.label(
            FRect::new(0.0, 0.0, 200.0, 30.0),
            "over",
            Size::Small,
            Theme::DARK.ink,
            Align::Left,
        );
        assert_eq!(layer.hit(10.0, 10.0), Some(Hit::A));
        assert_eq!(layer.hit(60.0, 10.0), Some(Hit::B));
        assert_eq!(layer.hit(160.0, 10.0), None);
        assert!(layer.covers(160.0, 10.0));
        assert!(!layer.covers(260.0, 10.0));
    }

    #[test]
    fn a_choice_fills_its_track_and_uses_the_passed_theme() {
        let text = Text::debug();
        let custom = Theme {
            accent: (10, 200, 100),
            ..Theme::DARK
        };
        let mut layer: Layer<Hit> = Layer::new(Scale::default(), custom);
        let options: Vec<String> = ["First", "Second", "Third", "Fourth"]
            .map(String::from)
            .into();
        let track = FRect::new(0.0, 0.0, 400.0, 30.0);
        layer.choice(&text, track, (&options, Some(1)), |i| i == 0, Hit::Option);
        let buttons: Vec<&Widget<Hit>> = layer.widgets.iter().filter(|w| w.hit.is_some()).collect();
        assert_eq!(buttons.len(), 4);
        let last = buttons[3].rect;
        assert!((last.x + last.w - 398.0).abs() < 0.01, "{last:?}");
        for (i, button) in buttons.iter().enumerate() {
            let r = button.rect;
            assert_eq!(layer.hit(r.x + r.w / 2.0, 15.0), Some(Hit::Option(i)));
        }
        assert!(matches!(
            buttons[0].kind,
            Kind::Button {
                on: false,
                style: Style::SegmentTint((10, 200, 100)),
                ..
            }
        ));
    }

    #[test]
    fn dpad_focus_moves_over_pressable_widgets_and_skips_labels() {
        let mut layer: Layer<Hit> = Layer::new(Scale::tv(1.0), Theme::DARK);
        // Non-pressable background and label should be ignored by focus indexing.
        layer.fill(FRect::new(0.0, 0.0, 400.0, 300.0), Theme::DARK.panel, 0.0);
        layer.label(
            FRect::new(0.0, 0.0, 400.0, 30.0),
            "Title",
            Size::Large,
            Theme::DARK.ink,
            Align::Center,
        );
        // 2x2 grid of buttons:
        //   A (0, 50)   B (200, 50)
        //   C (0, 150)  D (200, 150)
        layer.button(
            FRect::new(0.0, 50.0, 100.0, 50.0),
            ("A", None),
            Style::Chip,
            false,
            Hit::A,
        );
        layer.button(
            FRect::new(200.0, 50.0, 100.0, 50.0),
            ("B", None),
            Style::Chip,
            false,
            Hit::B,
        );
        layer.button(
            FRect::new(0.0, 150.0, 100.0, 50.0),
            ("C", None),
            Style::Chip,
            false,
            Hit::C,
        );
        layer.button(
            FRect::new(200.0, 150.0, 100.0, 50.0),
            ("D", None),
            Style::Chip,
            false,
            Hit::D,
        );

        assert_eq!(layer.focus(), None);
        assert_eq!(layer.activate(), None);
        assert_eq!(layer.pressable_count(), 4);

        // Pressing Down enters from the top row (A).
        assert!(layer.move_focus(Direction::Down));
        assert_eq!(layer.activate(), Some(Hit::A));

        // Right -> B, Down -> D, Left -> C, Up -> A.
        assert!(layer.move_focus(Direction::Right));
        assert_eq!(layer.activate(), Some(Hit::B));
        assert!(!layer.move_focus(Direction::Right), "does not wrap at edge");
        assert_eq!(layer.activate(), Some(Hit::B));

        assert!(layer.move_focus(Direction::Down));
        assert_eq!(layer.activate(), Some(Hit::D));

        assert!(layer.move_focus(Direction::Left));
        assert_eq!(layer.activate(), Some(Hit::C));

        assert!(layer.move_focus(Direction::Up));
        assert_eq!(layer.activate(), Some(Hit::A));

        // Restoring focus clamps out-of-range indices to None.
        layer.restore_focus(Some(2));
        assert_eq!(layer.activate(), Some(Hit::C));
        layer.restore_focus(Some(99));
        assert_eq!(layer.focus(), None);

        // Pressing Up with no focus enters from the bottom row (C or D).
        assert!(layer.move_focus(Direction::Up));
        assert!(matches!(layer.activate(), Some(Hit::C | Hit::D)));

        layer.clear_focus();
        assert_eq!(layer.focus(), None);
    }

    #[test]
    fn words_too_long_are_cut_with_an_ellipsis() {
        let text = Text::debug();
        let w = text.width("A");
        assert_eq!(fit(&text, "Short", 100.0 * w), "Short");
        let cut = fit(&text, "Electric Guitar (clean)", 10.0 * w);
        assert!(text.width(&cut) <= 10.0 * w, "{cut:?}");
        assert!(cut.ends_with("..."), "{cut:?}");
    }

    #[test]
    fn a_word_a_float_hair_wider_than_its_room_is_kept_whole() {
        let text = Text::debug();
        let word = text.width("EN");
        // The room a rectangle sized exactly to the word comes back with at large x.
        let x = 1937.0_f32;
        let room = (x + word) - x - 0.00006;
        assert!(room < word, "{room} vs {word}");
        assert_eq!(fit(&text, "EN", room), "EN");
        assert_eq!(fit(&text, "EN", word - 0.4), "EN");
    }

    #[test]
    fn a_word_no_wider_than_its_shortest_cut_never_vanishes() {
        let text = Text::debug();
        // "E..." is wider than "EN", so cutting saves nothing: the word stays whole.
        let room = text.width("E");
        assert_eq!(fit(&text, "EN", room), "EN");
        // A longer word in that room has nothing to show, and nothing is still the answer.
        assert_eq!(fit(&text, "English", room), "");
        assert_eq!(fit(&text, "", room), "");
    }

    #[test]
    fn text_field_lays_out_with_optional_clear_button() {
        let mut input = TextInput::new();
        let rect = FRect::new(20.0, 20.0, 300.0, 36.0);

        let mut layer: Layer<Hit> = Layer::new(Scale::mouse(1.0), Theme::DARK);
        let inner_empty = layer.text_field(
            rect,
            &input,
            "Search songs",
            Some(Glyph::Magnifier),
            Size::Small,
            Hit::A,
            Some(Hit::B),
        );
        assert_eq!(layer.pressable_count(), 1);
        assert_eq!(layer.hit(300.0, 35.0), Some(Hit::A));

        input.insert("queen");
        input.activate();
        let mut layer: Layer<Hit> = Layer::new(Scale::mouse(1.0), Theme::DARK);
        let inner_filled = layer.text_field(
            rect,
            &input,
            "Search songs",
            Some(Glyph::Magnifier),
            Size::Small,
            Hit::A,
            Some(Hit::B),
        );
        assert_eq!(layer.pressable_count(), 2);
        assert!(inner_filled.w < inner_empty.w);
        assert_eq!(layer.hit(100.0, 35.0), Some(Hit::A));
        assert_eq!(layer.hit(305.0, 35.0), Some(Hit::B));
    }

    #[test]
    fn slider_maps_pointer_and_steps_with_dpad() {
        let r = FRect::new(100.0, 50.0, 200.0, 30.0);
        assert_eq!(slider_value_at(r, 50.0), 0.0);
        assert!((slider_value_at(r, 200.0) - 0.5).abs() < 0.001);
        assert_eq!(slider_value_at(r, 400.0), 1.0);

        assert_eq!(slider_step(0.5, Direction::Left, 0.1), Some(0.4));
        assert_eq!(slider_step(0.5, Direction::Right, 0.1), Some(0.6));
        assert_eq!(slider_step(0.05, Direction::Left, 0.1), Some(0.0));
        assert_eq!(slider_step(0.95, Direction::Right, 0.1), Some(1.0));
        assert_eq!(slider_step(0.5, Direction::Up, 0.1), None);
        assert_eq!(slider_step(0.5, Direction::Down, 0.1), None);

        let mut layer: Layer<Hit> = Layer::new(Scale::mouse(1.0), Theme::DARK);
        layer.slider_with_range(r, 0.4, Some((0.2, 0.7)), false, Hit::A);
        assert_eq!(layer.hit(150.0, 65.0), Some(Hit::A));
        assert!(layer.move_focus(Direction::Down));
        assert_eq!(layer.activate(), Some(Hit::A));
    }

    #[test]
    fn layer_draws_onto_offscreen_surface_with_caller_cache() {
        let format = sm_text::argb8888().expect("ARGB8888 format");
        let surface = sdl3::surface::Surface::new(320, 120, format).expect("surface");
        let mut canvas = surface.into_canvas().expect("software canvas");
        let mut cache = TextCache::new(canvas.texture_creator());
        let text = Text::debug();

        let mut layer: Layer<Hit> = Layer::new(Scale::mouse(1.0), Theme::DARK);
        layer.fill(FRect::new(10.0, 10.0, 300.0, 100.0), Theme::DARK.panel, 8.0);
        layer.button(
            FRect::new(24.0, 24.0, 120.0, 34.0),
            ("Menu", None),
            Style::Chip,
            true,
            Hit::A,
        );
        layer.slider(FRect::new(24.0, 72.0, 240.0, 24.0), 0.5, false, Hit::B);

        cache.begin_frame();
        layer
            .draw_cached(&mut canvas, &mut cache, &text, Some((50.0, 40.0)))
            .expect("draw_cached on software surface");
    }
}
