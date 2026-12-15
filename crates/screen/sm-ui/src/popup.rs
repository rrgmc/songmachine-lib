//! Compact anchored choice list ([`PopupPicker`]) for dropdown filters and menus, with pointer,
//! touch, and D-pad support.

use sdl3::render::{Canvas, FRect, RenderTarget, WindowCanvas};
use sm_text::{Text, TextCache};

use crate::color::{Rgb, mix};
use crate::glyph::{Glyph, Picture};
use crate::scroll::{ScrollState, frect_to_clip, intersect_clip, scrollbar_width};
use crate::shapes::Shapes;
use crate::widget::{Align, Direction, Kind, Layer, Mode, Scale, Size, Style, Theme, inside};

/// Minimum scrollbar thumb height inside a popup, in points.
const MIN_THUMB_PT: f32 = 24.0;

/// One row of a [`PopupPicker`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PopupItem<H> {
    /// Dim section heading; non-interactive.
    Heading(String),
    /// Horizontal dividing rule; non-interactive.
    Separator,
    /// Selectable option row.
    Option {
        /// Primary label text.
        label: String,
        /// Optional dim detail text at the right (such as a count or current setting).
        detail: Option<String>,
        /// Whether this option is currently chosen (draws a checkmark at the left).
        checked: bool,
        /// Whether this option can be selected; disabled rows are dimmed and ignore hits/focus.
        enabled: bool,
        /// Payload returned when clicked or activated.
        hit: H,
    },
}

impl<H> PopupItem<H> {
    /// Creates an enabled, unchecked option row with `label` and `hit`.
    #[must_use]
    pub fn option(label: impl Into<String>, hit: H) -> Self {
        Self::Option {
            label: label.into(),
            detail: None,
            checked: false,
            enabled: true,
            hit,
        }
    }

    /// Creates a non-interactive section heading.
    #[must_use]
    pub fn heading(label: impl Into<String>) -> Self {
        Self::Heading(label.into())
    }

    /// Creates a horizontal separator rule.
    #[must_use]
    pub fn separator() -> Self {
        Self::Separator
    }

    /// Sets the right-aligned dim detail text on an option row (no-op on headings/separators).
    #[must_use]
    pub fn detail(mut self, detail: impl Into<String>) -> Self {
        if let Self::Option { detail: d, .. } = &mut self {
            *d = Some(detail.into());
        }
        self
    }

    /// Marks an option row as checked when `on` (no-op on headings/separators).
    #[must_use]
    pub fn checked(mut self, on: bool) -> Self {
        if let Self::Option { checked, .. } = &mut self {
            *checked = on;
        }
        self
    }

    /// Enables or disables an option row (no-op on headings/separators).
    #[must_use]
    pub fn enabled(mut self, on: bool) -> Self {
        if let Self::Option { enabled, .. } = &mut self {
            *enabled = on;
        }
        self
    }
}

struct Metrics {
    row_h: f32,
    heading_h: f32,
    separator_h: f32,
    pad_y: f32,
    apart: f32,
    inset: f32,
    row_pad: f32,
    gap: f32,
    check_w: f32,
}

impl Metrics {
    fn new(text: &Text, scale: Scale) -> Self {
        let row_h = match scale.mode {
            Mode::Mouse => (text.small().line_height() + scale.pt(10.0)).max(scale.pt(26.0)),
            Mode::Touch | Mode::Tv => scale.target(),
        };
        Self {
            row_h,
            heading_h: (text.tiny().line_height() + scale.pt(8.0)).max(scale.pt(20.0)),
            separator_h: scale.pt(9.0),
            pad_y: scale.pt(6.0),
            apart: scale.pt(4.0),
            inset: scale.pt(4.0),
            row_pad: scale.pt(8.0),
            gap: scale.pt(8.0),
            check_w: scale.pt(match scale.mode {
                Mode::Mouse | Mode::Touch => 16.0,
                Mode::Tv => 20.0,
            }),
        }
    }

    fn side(&self) -> f32 {
        self.inset + self.row_pad
    }

    fn height<H>(&self, item: &PopupItem<H>) -> f32 {
        match item {
            PopupItem::Heading(_) => self.heading_h,
            PopupItem::Separator => self.separator_h,
            PopupItem::Option { .. } => self.row_h,
        }
    }
}

/// Anchored popup list laid out into [`Layer`]s, with scrolling, click-outside dismissal, and
/// D-pad focus navigation.
#[derive(Debug, Clone)]
pub struct PopupPicker<H, P = Glyph> {
    /// Outer popup box bounds, in pixels.
    pub rect: FRect,
    /// Clipped scrollable body inside [`PopupPicker::rect`].
    pub body: FRect,
    /// Shadow, fill, and border of the box (drawn unclipped).
    pub frame: Layer<H, P>,
    /// Interactive rows (drawn clipped to [`PopupPicker::body`]).
    pub layer: Layer<H, P>,
    /// Hit payload returned when clicking outside [`PopupPicker::rect`].
    pub close: H,
    /// Clamped vertical scroll offset, in pixels.
    pub scroll: f32,
    content_h: f32,
}

impl<H: Copy, P: Picture> PopupPicker<H, P> {
    /// Lays out `items` in a box anchored to `anchor` (below it if room permits, flipping above
    /// otherwise), clamped within `within`, scrolled by `scroll` pixels. Clicking outside the box
    /// returns `close`.
    #[must_use]
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        text: &Text,
        scale: Scale,
        theme: Theme,
        anchor: FRect,
        within: FRect,
        items: &[PopupItem<H>],
        close: H,
        scroll: f32,
    ) -> Self {
        let m = Metrics::new(text, scale);
        let small = text.small();
        let words_x = m.check_w + m.gap;
        let inner_w = items
            .iter()
            .map(|item| match item {
                PopupItem::Heading(label) => text.tiny().width(label),
                PopupItem::Separator => 0.0,
                PopupItem::Option { label, detail, .. } => {
                    words_x
                        + small.width(label)
                        + detail
                            .as_deref()
                            .map_or(0.0, |d| 2.0 * m.gap + small.width(d))
                }
            })
            .fold(0.0, f32::max);
        // A pixel of slack, rounded up, so the widest row is never sized exactly to its words:
        // at large x its label rectangle comes back a float hair narrower than the word.
        let inner_w = (inner_w + 1.0).ceil();
        let content_h: f32 = items.iter().map(|item| m.height(item)).sum();

        let (y, h) = place(&m, anchor, within, content_h + 2.0 * m.pad_y);
        let scrollable = content_h > (h - 2.0 * m.pad_y).max(0.0);
        let sb_room = if scrollable {
            scrollbar_width(scale) + scale.pt(6.0)
        } else {
            0.0
        };
        let w = (inner_w + 2.0 * m.side() + sb_room)
            .max(anchor.w)
            .min(within.w)
            .max(0.0);
        let x = anchor.x.min(within.x + within.w - w).max(within.x);
        let rect = FRect::new(x, y, w, h);
        let body = FRect::new(
            rect.x,
            rect.y + m.pad_y,
            rect.w,
            (rect.h - 2.0 * m.pad_y).max(0.0),
        );
        let max_scroll = (content_h - body.h).max(0.0);
        let scroll = if scroll.is_finite() {
            scroll.clamp(0.0, max_scroll)
        } else {
            0.0
        };

        let mut frame = Layer::new(scale, theme);
        lay_frame(&mut frame, rect);

        let mut layer = Layer::new(scale, theme);
        let mut top = body.y - scroll;
        let faded = |c: Rgb| mix(c, theme.raised, 0.55);
        for item in items {
            let row_h = m.height(item);
            let row = FRect::new(
                rect.x + m.inset,
                top,
                (rect.w - 2.0 * m.inset - sb_room).max(0.0),
                row_h,
            );
            top += row_h;
            let left = row.x + m.row_pad;
            let right = row.x + row.w - m.row_pad;
            match item {
                PopupItem::Heading(label) => {
                    layer.label(
                        FRect::new(left, row.y, (right - left).max(0.0), row.h),
                        label,
                        Size::Tiny,
                        theme.dim,
                        Align::Left,
                    );
                }
                PopupItem::Separator => {
                    let line = scale.pt(1.0).max(1.0);
                    layer.fill(
                        FRect::new(
                            left,
                            row.y + (row.h - line) / 2.0,
                            (right - left).max(0.0),
                            line,
                        ),
                        theme.line,
                        0.0,
                    );
                }
                PopupItem::Option {
                    label,
                    detail,
                    checked,
                    enabled,
                    hit,
                } => {
                    let ink = |c: Rgb| if *enabled { c } else { faded(c) };
                    if *enabled {
                        layer.button(row, ("", None), Style::Segment, false, *hit);
                    }
                    let mid = row.y + row.h / 2.0;
                    if *checked {
                        let side = m.check_w;
                        layer.push(
                            FRect::new(left, mid - side / 2.0, side, side),
                            Kind::Picture {
                                glyph: Glyph::Check.into(),
                                color: ink(theme.accent),
                            },
                            None,
                        );
                    }
                    let start = left + words_x;
                    let mut end = right;
                    if let Some(detail) = detail {
                        let room = (end - start).max(0.0);
                        let left_over = room - small.width(label) - 2.0 * m.gap;
                        let detail_w = small.width(detail).min(left_over.max(room / 2.0));
                        layer.label(
                            FRect::new(end - detail_w, row.y, detail_w, row.h),
                            detail,
                            Size::Small,
                            ink(theme.dim),
                            Align::Right,
                        );
                        end -= detail_w + 2.0 * m.gap;
                    }
                    layer.label(
                        FRect::new(start, row.y, (end - start).max(0.0), row.h),
                        label,
                        Size::Small,
                        ink(theme.ink),
                        Align::Left,
                    );
                }
            }
        }

        Self {
            rect,
            body,
            frame,
            layer,
            close,
            scroll,
            content_h,
        }
    }

    /// Maximum scroll offset in pixels.
    #[must_use]
    pub fn max_scroll(&self) -> f32 {
        (self.content_h - self.body.h).max(0.0)
    }

    /// Hit payload at `(x, y)`: an enabled option inside [`PopupPicker::body`], `None` on padding
    /// or non-interactive rows, and [`PopupPicker::close`] outside [`PopupPicker::rect`].
    #[must_use]
    pub fn hit(&self, x: f32, y: f32) -> Option<H> {
        if !inside(self.rect, x, y) {
            return Some(self.close);
        }
        if !inside(self.body, x, y) {
            return None;
        }
        self.layer.hit(x, y)
    }

    /// Whether `(x, y)` lies inside [`PopupPicker::rect`].
    #[must_use]
    pub fn covers(&self, x: f32, y: f32) -> bool {
        inside(self.rect, x, y)
    }

    /// Index of the currently focused enabled option, if D-pad focus is active.
    #[must_use]
    pub fn focus(&self) -> Option<usize> {
        self.layer.focus()
    }

    /// Restores D-pad focus across rebuilds, dropping it if out of range.
    pub fn restore_focus(&mut self, focus: Option<usize>) {
        self.layer.restore_focus(focus);
    }

    /// Clears D-pad focus.
    pub fn clear_focus(&mut self) {
        self.layer.clear_focus();
    }

    /// Hit payload of the focused option, for D-pad OK / Enter activation.
    #[must_use]
    pub fn activate(&self) -> Option<H> {
        self.layer.activate()
    }

    /// Moves D-pad focus in `direction` and auto-scrolls `state` to keep the focused option
    /// inside [`PopupPicker::body`]. Returns whether focus moved.
    pub fn move_focus(&mut self, direction: Direction, state: &mut ScrollState) -> bool {
        state.set_bounds(self.body.h, self.content_h);
        if !self.layer.move_focus(direction) {
            return false;
        }
        if let Some(widget) = self.layer.focused() {
            state.ensure_rect_visible(self.body, widget.rect, 0.0);
        }
        true
    }

    /// Draws the popup frame, clipped rows, and scrollbar indicator if scrollable.
    pub fn draw(
        &self,
        canvas: &mut WindowCanvas,
        text: &Text,
        pointer: Option<(f32, f32)>,
    ) -> Result<(), sdl3::Error> {
        self.frame.draw(canvas, text, None)?;
        self.draw_body(canvas, pointer, |canvas, p| {
            self.layer.draw(canvas, text, p)
        })
    }

    /// Draws the popup frame, clipped rows, and scrollbar onto any render target using a
    /// caller-owned [`TextCache`].
    pub fn draw_cached<T: RenderTarget, C>(
        &self,
        canvas: &mut Canvas<T>,
        cache: &mut TextCache<C>,
        text: &Text,
        pointer: Option<(f32, f32)>,
    ) -> Result<(), sdl3::Error> {
        self.frame.draw_cached(canvas, cache, text, None)?;
        self.draw_body(canvas, pointer, |canvas, p| {
            self.layer.draw_cached(canvas, cache, text, p)
        })
    }

    fn draw_body<T: RenderTarget>(
        &self,
        canvas: &mut Canvas<T>,
        pointer: Option<(f32, f32)>,
        draw_rows: impl FnOnce(&mut Canvas<T>, Option<(f32, f32)>) -> Result<(), sdl3::Error>,
    ) -> Result<(), sdl3::Error> {
        let previous = canvas.clip_rect();
        let clip = intersect_clip(previous, frect_to_clip(self.body));
        canvas.set_clip_rect(clip);
        let pointer = pointer.filter(|&(x, y)| inside(self.body, x, y));
        let drawn = draw_rows(canvas, pointer);
        canvas.set_clip_rect(previous);
        drawn?;

        if self.max_scroll() > 0.0 {
            let scale = self.layer.scale;
            let theme = self.layer.theme;
            let track_w = scrollbar_width(scale);
            let pad = scale.pt(3.0);
            let track = FRect::new(
                self.body.x + self.body.w - track_w - pad,
                self.body.y,
                track_w,
                self.body.h,
            );
            let mut state = ScrollState::new();
            state.set_bounds(self.body.h, self.content_h);
            state.set_offset(self.scroll);
            if let Some(thumb) = state.thumb_rect(track, scale.pt(MIN_THUMB_PT)) {
                let mut pen = Shapes::default();
                pen.rounded(thumb, track_w / 2.0, theme.dim);
                pen.draw(canvas)?;
            }
        }
        Ok(())
    }
}

fn place(m: &Metrics, anchor: FRect, within: FRect, full_h: f32) -> (f32, f32) {
    let gap = m.apart;
    let bottom = within.y + within.h;
    let under = anchor.y + anchor.h + gap;
    let room_under = (bottom - under).max(0.0);
    let room_over = (anchor.y - gap - within.y).max(0.0);
    if full_h <= room_under {
        return (under, full_h);
    }
    if full_h <= room_over {
        return (anchor.y - gap - full_h, full_h);
    }
    let least = full_h.min(within.h).min(2.0 * m.pad_y + 4.0 * m.row_h);
    if room_under >= room_over && room_under >= least {
        (under, room_under)
    } else if room_over > room_under && room_over >= least {
        (anchor.y - gap - room_over, room_over)
    } else {
        let h = full_h.min(within.h).max(0.0);
        (under.min(bottom - h).max(within.y), h)
    }
}

fn lay_frame<H: Copy, P: Picture>(layer: &mut Layer<H, P>, rect: FRect) {
    let s = layer.scale;
    let theme = layer.theme;
    let radius = s.pt(10.0);
    for i in (1..=3u8).rev() {
        let step = s.pt(3.0) * f32::from(i);
        let shade = 2 + i * 3;
        layer.fill(
            FRect::new(
                rect.x - step,
                rect.y - step / 2.0,
                rect.w + 2.0 * step,
                rect.h + 2.0 * step,
            ),
            (shade, shade, shade + 4),
            radius + step,
        );
    }
    layer.fill(rect, theme.raised, radius);
    layer.push(
        rect,
        Kind::Outline {
            color: theme.line,
            radius,
        },
        None,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Hit {
        Close,
        Pick(usize),
    }

    fn within() -> FRect {
        FRect::new(0.0, 0.0, 800.0, 600.0)
    }

    fn make_items(n: usize) -> Vec<PopupItem<Hit>> {
        (0..n)
            .map(|i| PopupItem::option(format!("Choice {i}"), Hit::Pick(i)).checked(i == 0))
            .collect()
    }

    #[test]
    fn hangs_under_anchor_and_flips_above_when_short() {
        let text = Text::debug();
        let items = make_items(3);

        let top = FRect::new(100.0, 50.0, 80.0, 30.0);
        let below = PopupPicker::<Hit>::new(
            &text,
            Scale::mouse(1.0),
            Theme::DARK,
            top,
            within(),
            &items,
            Hit::Close,
            0.0,
        );
        assert!(below.rect.y >= top.y + top.h);
        assert_eq!(below.max_scroll(), 0.0);

        let low = FRect::new(100.0, 550.0, 80.0, 30.0);
        let above = PopupPicker::<Hit>::new(
            &text,
            Scale::mouse(1.0),
            Theme::DARK,
            low,
            within(),
            &items,
            Hit::Close,
            0.0,
        );
        assert!(above.rect.y + above.rect.h <= low.y);
    }

    #[test]
    fn clicks_outside_close_and_disabled_items_are_skipped() {
        let text = Text::debug();
        let items = vec![
            PopupItem::heading("Languages"),
            PopupItem::option("English", Hit::Pick(0)).checked(true),
            PopupItem::separator(),
            PopupItem::option("Japanese", Hit::Pick(1)).enabled(false),
            PopupItem::option("Portuguese", Hit::Pick(2)).detail("120"),
        ];
        let anchor = FRect::new(50.0, 40.0, 120.0, 30.0);
        let popup = PopupPicker::<Hit>::new(
            &text,
            Scale::mouse(1.0),
            Theme::DARK,
            anchor,
            within(),
            &items,
            Hit::Close,
            0.0,
        );
        assert_eq!(popup.hit(5.0, 5.0), Some(Hit::Close));
        assert!(popup.covers(popup.rect.x + 10.0, popup.rect.y + 10.0));
        // Only the 2 enabled options are pressable.
        assert_eq!(popup.layer.pressable_count(), 2);
    }

    #[test]
    fn dpad_focus_walks_options_and_auto_scrolls_long_list() {
        let text = Text::debug();
        let items = make_items(30);
        let anchor = FRect::new(40.0, 40.0, 140.0, 44.0);
        let short_room = FRect::new(0.0, 0.0, 800.0, 260.0);
        let mut scroll = ScrollState::new();

        let mut popup = PopupPicker::<Hit>::new(
            &text,
            Scale::tv(1.0),
            Theme::DARK,
            anchor,
            short_room,
            &items,
            Hit::Close,
            scroll.offset(),
        );
        assert!(popup.max_scroll() > 0.0);
        assert!(popup.move_focus(Direction::Down, &mut scroll));
        assert_eq!(popup.activate(), Some(Hit::Pick(0)));

        // Step down past the visible rows and verify scroll advances.
        for _ in 0..8 {
            assert!(popup.move_focus(Direction::Down, &mut scroll));
        }
        assert_eq!(popup.activate(), Some(Hit::Pick(8)));
        assert!(scroll.offset() > 0.0);
    }

    #[test]
    fn the_widest_row_keeps_its_label_whole_anywhere_on_screen() {
        let text = Text::debug();
        let small = text.small();
        let items = vec![
            PopupItem::option("EN", Hit::Pick(0))
                .detail("361")
                .checked(true),
            PopupItem::option("PT", Hit::Pick(1)).detail("12"),
        ];
        let screen = FRect::new(0.0, 0.0, 2400.0, 1200.0);
        let mut placed = 0;
        for step in 0..=40 {
            let scale = 1.0 + step as f32 * 0.05;
            for scale in [Scale::mouse(scale), Scale::touch(scale)] {
                for x in 600..=1950 {
                    let anchor = FRect::new(x as f32 + 0.37, 300.0, 1.0, 30.0);
                    let popup = PopupPicker::<Hit>::new(
                        &text,
                        scale,
                        Theme::DARK,
                        anchor,
                        screen,
                        &items,
                        Hit::Close,
                        0.0,
                    );
                    for widget in &popup.layer.widgets {
                        if let Kind::Label { text: words, .. } = &widget.kind {
                            if words != "EN" {
                                continue;
                            }
                            placed += 1;
                            assert!(
                                widget.rect.w >= small.width(words),
                                "{words:?} gets {} at x {x}, {scale:?}",
                                widget.rect.w
                            );
                            assert_eq!(crate::widget::fit(small, words, widget.rect.w), *words);
                        }
                    }
                }
            }
        }
        assert_eq!(placed, 41 * 2 * 1351);
    }
}
