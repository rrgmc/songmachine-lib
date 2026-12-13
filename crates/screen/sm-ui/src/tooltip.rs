//! Hover and focus tooltip callouts for key hints on desktop, plus an optional hover delay timer
//! that cooperates with on-demand rendering.

use std::time::Duration;

use sdl3::render::{Canvas, FRect, RenderTarget, WindowCanvas};
use sm_text::{Text, TextCache};

use crate::glyph::Glyph;
use crate::widget::{Align, Kind, Layer, Scale, Size, Theme};

/// Default delay before a hover tooltip appears.
pub const DEFAULT_TOOLTIP_DELAY: Duration = Duration::from_millis(400);

/// A compact callout placed above (or below) an anchor widget, clamped inside `within`.
#[derive(Debug, Clone)]
pub struct Tooltip {
    /// Outer bounds of the tooltip box, in pixels.
    pub rect: FRect,
    /// Pre-laid-out shapes and labels.
    layer: Layer<(), Glyph>,
}

impl Tooltip {
    /// Lays out a tooltip showing `label` (and an optional dimmed `shortcut`, such as `"Space"`),
    /// centered horizontally over `anchor` and placed above it (flipping below when there is no
    /// room above), clamped inside `within`.
    #[must_use]
    pub fn new(
        text: &Text,
        scale: Scale,
        theme: Theme,
        anchor: FRect,
        within: FRect,
        label: &str,
        shortcut: Option<&str>,
    ) -> Self {
        let small = text.small();
        let pad_x = scale.pt(8.0);
        let pad_y = scale.pt(5.0);
        let gap = scale.pt(6.0);
        let apart = scale.pt(6.0);
        let radius = scale.pt(6.0);

        let shortcut = shortcut.filter(|s| !s.is_empty());
        let label_w = small.width(label);
        let shortcut_w = shortcut.map_or(0.0, |s| small.width(s));
        let between = if shortcut.is_some() && !label.is_empty() {
            gap
        } else {
            0.0
        };
        let inner_w = label_w + between + shortcut_w;
        let w = (inner_w + 2.0 * pad_x).min(within.w).max(0.0);
        let h = (small.line_height() + 2.0 * pad_y).min(within.h).max(0.0);

        let centered_x = anchor.x + (anchor.w - w) / 2.0;
        let x = centered_x.min(within.x + within.w - w).max(within.x);

        let above_y = anchor.y - apart - h;
        let below_y = anchor.y + anchor.h + apart;
        let y = if above_y >= within.y {
            above_y
        } else if below_y + h <= within.y + within.h {
            below_y
        } else {
            above_y.min(within.y + within.h - h).max(within.y)
        };

        let rect = FRect::new(x, y, w, h);
        let mut layer = Layer::new(scale, theme);

        // Subtle drop shadow under the callout so it separates cleanly from bars and panels.
        for i in (1..=2u8).rev() {
            let step = scale.pt(2.0) * f32::from(i);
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

        let content_w = (rect.w - 2.0 * pad_x).max(0.0);
        if let Some(key) = shortcut {
            let key_w = shortcut_w.min(content_w);
            let main_w = (content_w - key_w - between).max(0.0);
            if !label.is_empty() && main_w > 0.0 {
                layer.label(
                    FRect::new(rect.x + pad_x, rect.y, main_w, rect.h),
                    label,
                    Size::Small,
                    theme.ink,
                    Align::Left,
                );
            }
            layer.label(
                FRect::new(rect.x + rect.w - pad_x - key_w, rect.y, key_w, rect.h),
                key,
                Size::Small,
                theme.dim,
                Align::Right,
            );
        } else {
            layer.label(
                FRect::new(rect.x + pad_x, rect.y, content_w, rect.h),
                label,
                Size::Small,
                theme.ink,
                Align::Center,
            );
        }

        Self { rect, layer }
    }

    /// Draws the tooltip.
    pub fn draw(&self, canvas: &mut WindowCanvas, text: &Text) -> Result<(), sdl3::Error> {
        self.layer.draw(canvas, text, None)
    }

    /// Draws the tooltip onto any render target using a caller-owned [`TextCache`].
    pub fn draw_cached<T: RenderTarget, C>(
        &self,
        canvas: &mut Canvas<T>,
        cache: &mut TextCache<C>,
        text: &Text,
    ) -> Result<(), sdl3::Error> {
        self.layer.draw_cached(canvas, cache, text, None)
    }
}

/// Hover timer for showing a [`Tooltip`] only after the pointer rests on the same target `T` for
/// a configured delay.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TooltipDelay<T> {
    delay: Duration,
    hovered: Option<T>,
    elapsed: Duration,
}

impl<T: PartialEq> Default for TooltipDelay<T> {
    fn default() -> Self {
        Self::new(DEFAULT_TOOLTIP_DELAY)
    }
}

impl<T: PartialEq> TooltipDelay<T> {
    /// Creates a timer that shows a tooltip after `delay`.
    #[must_use]
    pub fn new(delay: Duration) -> Self {
        Self {
            delay,
            hovered: None,
            elapsed: Duration::ZERO,
        }
    }

    /// Updates the currently hovered target. Changing targets resets the delay timer; passing
    /// `None` clears the tooltip immediately. Returns `true` if visibility changed.
    pub fn set_hovered(&mut self, target: Option<T>) -> bool {
        let was_visible = self.visible().is_some();
        if self.hovered != target {
            self.hovered = target;
            self.elapsed = Duration::ZERO;
        }
        self.visible().is_some() != was_visible
    }

    /// Advances the timer by `dt`. Returns `true` if the tooltip just became visible.
    pub fn advance(&mut self, dt: Duration) -> bool {
        if self.hovered.is_none() || self.elapsed >= self.delay || dt.is_zero() {
            return false;
        }
        self.elapsed = self.elapsed.saturating_add(dt).min(self.delay);
        self.elapsed >= self.delay
    }

    /// The hovered target once the delay has elapsed, or `None` while waiting or unhovered.
    #[must_use]
    pub fn visible(&self) -> Option<&T> {
        if self.elapsed >= self.delay {
            self.hovered.as_ref()
        } else {
            None
        }
    }

    /// Time remaining until the tooltip becomes visible, or `None` if nothing is waiting.
    #[must_use]
    pub fn next_show_in(&self) -> Option<Duration> {
        if self.hovered.is_some() && self.elapsed < self.delay {
            Some(self.delay - self.elapsed)
        } else {
            None
        }
    }

    /// Immediately clears any pending or visible tooltip.
    pub fn clear(&mut self) {
        self.hovered = None;
        self.elapsed = Duration::ZERO;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn within() -> FRect {
        FRect::new(0.0, 0.0, 800.0, 600.0)
    }

    #[test]
    fn places_above_anchor_and_flips_below_near_top_edge() {
        let text = Text::debug();
        let bottom_anchor = FRect::new(350.0, 540.0, 48.0, 48.0);
        let tip = Tooltip::new(
            &text,
            Scale::mouse(1.0),
            Theme::DARK,
            bottom_anchor,
            within(),
            "Play / Pause",
            Some("Space"),
        );
        assert!(tip.rect.y + tip.rect.h <= bottom_anchor.y);
        assert!(tip.rect.x >= 0.0 && tip.rect.x + tip.rect.w <= 800.0);

        let top_anchor = FRect::new(350.0, 4.0, 48.0, 30.0);
        let flipped = Tooltip::new(
            &text,
            Scale::mouse(1.0),
            Theme::DARK,
            top_anchor,
            within(),
            "Search",
            Some("/"),
        );
        assert!(flipped.rect.y >= top_anchor.y + top_anchor.h);
    }

    #[test]
    fn clamps_horizontally_at_left_and_right_edges() {
        let text = Text::debug();
        let left = FRect::new(0.0, 200.0, 20.0, 30.0);
        let tip_left = Tooltip::new(
            &text,
            Scale::mouse(1.0),
            Theme::DARK,
            left,
            within(),
            "Very long tooltip label",
            None,
        );
        assert!(tip_left.rect.x >= 0.0);

        let right = FRect::new(780.0, 200.0, 20.0, 30.0);
        let tip_right = Tooltip::new(
            &text,
            Scale::mouse(1.0),
            Theme::DARK,
            right,
            within(),
            "Very long tooltip label",
            None,
        );
        assert!(tip_right.rect.x + tip_right.rect.w <= 800.0 + 0.01);
    }

    #[test]
    fn hover_delay_waits_and_resets_on_target_change() {
        let mut timer = TooltipDelay::new(Duration::from_millis(400));
        assert_eq!(timer.visible(), None);
        assert_eq!(timer.next_show_in(), None);

        assert!(!timer.set_hovered(Some(1)));
        assert_eq!(timer.next_show_in(), Some(Duration::from_millis(400)));
        assert!(!timer.advance(Duration::from_millis(250)));
        assert_eq!(timer.visible(), None);
        assert_eq!(timer.next_show_in(), Some(Duration::from_millis(150)));

        // Switching target resets the timer.
        assert!(!timer.set_hovered(Some(2)));
        assert_eq!(timer.next_show_in(), Some(Duration::from_millis(400)));
        assert!(timer.advance(Duration::from_millis(400)));
        assert_eq!(timer.visible(), Some(&2));
        assert_eq!(timer.next_show_in(), None);

        // Leaving hides immediately.
        assert!(timer.set_hovered(None));
        assert_eq!(timer.visible(), None);
    }
}
