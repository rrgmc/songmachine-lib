//! Scrollable viewport state and clipped [`ScrollView`] container.
//!
//! Supports mouse-wheel scrolling, touch-drag scrolling with a tap-slop threshold, proportional
//! scrollbar thumb geometry and dragging, and auto-scrolling to keep a D-pad-focused widget in
//! view.

use sdl3::rect::Rect;
use sdl3::render::{Canvas, ClippingRect, FRect, RenderTarget, WindowCanvas};
use sm_text::{Text, TextCache};

use crate::glyph::{Glyph, Picture};
use crate::shapes::Shapes;
use crate::widget::{Direction, Layer, Mode, Scale, inside};

/// Minimum scrollbar thumb height, in points.
const MIN_THUMB_PT: f32 = 24.0;

/// Active touch-drag tracking inside [`ScrollState`].
#[derive(Debug, Clone, Copy, PartialEq)]
struct TouchDrag {
    start_y: f32,
    last_y: f32,
    dragging: bool,
}

/// Application-owned vertical scroll state: offset, bounds, touch drag, and thumb drag.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct ScrollState {
    offset: f32,
    viewport_h: f32,
    content_h: f32,
    touch: Option<TouchDrag>,
    dragging_thumb: bool,
}

impl ScrollState {
    /// Creates a scroll state at offset `0.0`.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Current scroll offset in pixels (`0.0..=max_scroll()`).
    #[must_use]
    pub fn offset(&self) -> f32 {
        self.offset
    }

    /// Visible viewport height in pixels.
    #[must_use]
    pub fn viewport_h(&self) -> f32 {
        self.viewport_h
    }

    /// Total scrollable content height in pixels.
    #[must_use]
    pub fn content_h(&self) -> f32 {
        self.content_h
    }

    /// Maximum scroll offset in pixels (`(content_h - viewport_h).max(0.0)`).
    #[must_use]
    pub fn max_scroll(&self) -> f32 {
        (self.content_h - self.viewport_h).max(0.0)
    }

    /// Whether the content is taller than the viewport.
    #[must_use]
    pub fn can_scroll(&self) -> bool {
        self.max_scroll() > 0.0
    }

    /// Updates `viewport_h` and `content_h` and clamps [`ScrollState::offset`] to the new range.
    pub fn set_bounds(&mut self, viewport_h: f32, content_h: f32) {
        self.viewport_h = sanitize_non_negative(viewport_h);
        self.content_h = sanitize_non_negative(content_h);
        self.clamp();
    }

    /// Sets the scroll offset, clamped to `0.0..=max_scroll()`. Returns whether it changed.
    pub fn set_offset(&mut self, offset: f32) -> bool {
        let next = if offset.is_finite() {
            offset.clamp(0.0, self.max_scroll())
        } else {
            0.0
        };
        if (next - self.offset).abs() < f32::EPSILON {
            return false;
        }
        self.offset = next;
        true
    }

    /// Clamps the current offset into `0.0..=max_scroll()`.
    pub fn clamp(&mut self) {
        let max = self.max_scroll();
        if !self.offset.is_finite() {
            self.offset = 0.0;
        } else {
            self.offset = self.offset.clamp(0.0, max);
        }
    }

    /// Scrolls by `delta_px` pixels (positive scrolls down toward later items). Returns whether
    /// the offset changed.
    pub fn scroll_by(&mut self, delta_px: f32) -> bool {
        if !delta_px.is_finite() {
            return false;
        }
        self.set_offset(self.offset + delta_px)
    }

    /// Applies an SDL mouse-wheel delta (`wheel_y > 0` scrolls up toward `0.0`), moving `step_px`
    /// pixels per wheel step. Returns whether the offset changed.
    pub fn wheel(&mut self, wheel_y: f32, step_px: f32) -> bool {
        if !wheel_y.is_finite() || !step_px.is_finite() {
            return false;
        }
        self.scroll_by(-wheel_y * step_px)
    }

    /// Records a touch press at screen `y` to distinguish a tap from a scroll drag.
    pub fn begin_touch(&mut self, y: f32) {
        self.touch = Some(TouchDrag {
            start_y: y,
            last_y: y,
            dragging: false,
        });
    }

    /// Updates an active touch gesture with a new `y` position. Once movement exceeds `slop`
    /// pixels, enters drag mode and scrolls the content with the finger. Returns `true` while
    /// dragging (meaning the release should not trigger a tap).
    pub fn move_touch(&mut self, y: f32, slop: f32) -> bool {
        let Some(mut drag) = self.touch else {
            return false;
        };
        let slop = slop.max(0.0);
        if !drag.dragging && (y - drag.start_y).abs() >= slop {
            drag.dragging = true;
            drag.last_y = drag.start_y;
        }
        if drag.dragging {
            let dy = drag.last_y - y;
            drag.last_y = y;
            self.touch = Some(drag);
            self.scroll_by(dy);
            true
        } else {
            self.touch = Some(drag);
            false
        }
    }

    /// Finishes the current touch gesture and returns `true` if it was a scroll drag (not a tap).
    pub fn end_touch(&mut self) -> bool {
        self.touch.take().is_some_and(|d| d.dragging)
    }

    /// Whether a touch gesture is currently dragging the scroll offset.
    #[must_use]
    pub fn is_touch_dragging(&self) -> bool {
        self.touch.is_some_and(|d| d.dragging)
    }

    /// Marks the scrollbar thumb as being dragged.
    pub fn begin_thumb_drag(&mut self) {
        self.dragging_thumb = true;
    }

    /// Clears scrollbar thumb dragging state.
    pub fn end_thumb_drag(&mut self) {
        self.dragging_thumb = false;
    }

    /// Whether the scrollbar thumb is currently being dragged.
    #[must_use]
    pub fn is_thumb_dragging(&self) -> bool {
        self.dragging_thumb
    }

    /// Adjusts the scroll offset minimally so the content-space interval `[item_top, item_top +
    /// item_h]` (padded by `margin`) lies inside `[offset, offset + viewport_h]`. Returns whether
    /// the offset changed.
    pub fn ensure_visible(&mut self, item_top: f32, item_h: f32, margin: f32) -> bool {
        if self.viewport_h <= 0.0 || !self.can_scroll() {
            return false;
        }
        let margin = margin.max(0.0);
        let top = (item_top - margin).max(0.0);
        let bottom = item_top + item_h + margin;
        let next = if top < self.offset {
            top
        } else if bottom > self.offset + self.viewport_h {
            bottom - self.viewport_h
        } else {
            return false;
        };
        self.set_offset(next)
    }

    /// Adjusts the scroll offset minimally so `widget_rect` (in screen coordinates, already shifted
    /// by `-self.offset` relative to `viewport.y`) lies inside `viewport` with `margin` padding.
    /// Returns whether the offset changed.
    pub fn ensure_rect_visible(
        &mut self,
        viewport: FRect,
        widget_rect: FRect,
        margin: f32,
    ) -> bool {
        let content_top = (widget_rect.y - viewport.y) + self.offset;
        self.ensure_visible(content_top, widget_rect.h, margin)
    }

    /// Computes the scrollbar thumb rectangle inside `track`, or `None` when the content fits
    /// without scrolling.
    #[must_use]
    pub fn thumb_rect(&self, track: FRect, min_thumb_h: f32) -> Option<FRect> {
        let max = self.max_scroll();
        if max <= 0.0 || self.content_h <= 0.0 || track.h <= 0.0 {
            return None;
        }
        let thumb_h = ((self.viewport_h / self.content_h) * track.h)
            .max(min_thumb_h.min(track.h))
            .min(track.h);
        let travel = (track.h - thumb_h).max(0.0);
        let frac = (self.offset / max).clamp(0.0, 1.0);
        Some(FRect::new(
            track.x,
            track.y + travel * frac,
            track.w,
            thumb_h,
        ))
    }

    /// Maps a pointer `y` coordinate along `track` to a scroll offset (centering the thumb under
    /// `y`). Returns whether the offset changed.
    pub fn scroll_to_thumb_y(&mut self, track: FRect, y: f32, min_thumb_h: f32) -> bool {
        let Some(thumb) = self.thumb_rect(track, min_thumb_h) else {
            return false;
        };
        let travel = track.h - thumb.h;
        if travel <= 0.0 {
            return false;
        }
        let frac = ((y - track.y - thumb.h / 2.0) / travel).clamp(0.0, 1.0);
        self.set_offset(frac * self.max_scroll())
    }
}

fn sanitize_non_negative(v: f32) -> f32 {
    if v.is_finite() { v.max(0.0) } else { 0.0 }
}

/// Visual scrollbar track width at `scale`, in pixels.
#[must_use]
pub fn scrollbar_width(scale: Scale) -> f32 {
    scale.pt(match scale.mode {
        Mode::Mouse | Mode::Touch => 6.0,
        Mode::Tv => 8.0,
    })
}

/// Interactive scrollbar hit gutter width at `scale`, in pixels.
#[must_use]
pub fn scrollbar_hit_width(scale: Scale) -> f32 {
    scale.pt(match scale.mode {
        Mode::Mouse => 14.0,
        Mode::Touch => 24.0,
        Mode::Tv => 14.0,
    })
}

/// A clipped scrollable viewport holding a [`Layer`] and an optional scrollbar.
#[derive(Debug, Clone)]
pub struct ScrollView<H, P = Glyph> {
    /// Visible bounds in pixels; content is clipped to this rectangle for both drawing and hits.
    pub viewport: FRect,
    /// Scrollable content widgets (positioned at `viewport.y - scroll`).
    pub content: Layer<H, P>,
    /// Scrollbar track rectangle along the right edge of [`ScrollView::viewport`].
    pub track: FRect,
    /// Interactive gutter around [`ScrollView::track`] that accepts scrollbar drags.
    pub gutter: FRect,
    /// Scrollbar thumb rectangle, or `None` when the content fits without scrolling.
    pub thumb: Option<FRect>,
    /// Optional hit payload returned when clicking the scrollbar gutter while scrollable.
    pub scrollbar_hit: Option<H>,
    scroll: f32,
    content_h: f32,
}

impl<H: Copy, P: Picture> ScrollView<H, P> {
    /// Wraps a `content` layer already positioned at `viewport.y - scroll`, computing scrollbar
    /// geometry for `content_h`.
    #[must_use]
    pub fn new(
        viewport: FRect,
        content: Layer<H, P>,
        content_h: f32,
        scroll: f32,
        scrollbar_hit: Option<H>,
    ) -> Self {
        let scale = content.scale;
        let pad = scale.pt(3.0);
        let track_w = scrollbar_width(scale);
        let gutter_w = scrollbar_hit_width(scale).min(viewport.w);
        let track = FRect::new(
            (viewport.x + viewport.w - track_w - pad).max(viewport.x),
            viewport.y + pad,
            track_w,
            (viewport.h - 2.0 * pad).max(0.0),
        );
        let gutter = FRect::new(
            viewport.x + viewport.w - gutter_w,
            viewport.y,
            gutter_w,
            viewport.h,
        );
        let mut state = ScrollState::new();
        state.set_bounds(viewport.h, content_h);
        state.set_offset(scroll);
        let thumb = state.thumb_rect(track, scale.pt(MIN_THUMB_PT));
        Self {
            viewport,
            content,
            track,
            gutter,
            thumb,
            scrollbar_hit,
            scroll: state.offset(),
            content_h: state.content_h(),
        }
    }

    /// Wraps an unshifted `content` layer (laid out starting at `viewport.y`), shifting it up by
    /// the clamped `scroll` offset.
    #[must_use]
    pub fn from_unshifted(
        viewport: FRect,
        mut content: Layer<H, P>,
        content_h: f32,
        scroll: f32,
        scrollbar_hit: Option<H>,
    ) -> Self {
        let max = (sanitize_non_negative(content_h) - sanitize_non_negative(viewport.h)).max(0.0);
        let clamped = if scroll.is_finite() {
            scroll.clamp(0.0, max)
        } else {
            0.0
        };
        if clamped != 0.0 {
            content.shift(-clamped);
        }
        Self::new(viewport, content, content_h, clamped, scrollbar_hit)
    }

    /// Clamped scroll offset used by this layout, in pixels.
    #[must_use]
    pub fn scroll(&self) -> f32 {
        self.scroll
    }

    /// Maximum scroll offset in pixels.
    #[must_use]
    pub fn max_scroll(&self) -> f32 {
        (self.content_h - self.viewport.h).max(0.0)
    }

    /// Minimum thumb height used for this viewport's scale, in pixels.
    #[must_use]
    pub fn min_thumb_h(&self) -> f32 {
        self.content.scale.pt(MIN_THUMB_PT)
    }

    /// Hit payload at `(x, y)`, returning `None` outside [`ScrollView::viewport`].
    #[must_use]
    pub fn hit(&self, x: f32, y: f32) -> Option<H> {
        if !inside(self.viewport, x, y) {
            return None;
        }
        if self.thumb.is_some()
            && inside(self.gutter, x, y)
            && let Some(hit) = self.scrollbar_hit
        {
            return Some(hit);
        }
        self.content.hit(x, y)
    }

    /// Whether `(x, y)` lies inside [`ScrollView::viewport`].
    #[must_use]
    pub fn covers(&self, x: f32, y: f32) -> bool {
        inside(self.viewport, x, y)
    }

    /// Moves D-pad focus in `direction` inside [`ScrollView::content`] and auto-scrolls `state`
    /// so the newly focused widget stays in view. Returns whether focus moved.
    pub fn move_focus(&mut self, direction: Direction, state: &mut ScrollState) -> bool {
        state.set_bounds(self.viewport.h, self.content_h);
        if !self.content.move_focus(direction) {
            return false;
        }
        if let Some(widget) = self.content.focused() {
            let margin = self.content.scale.gap();
            state.ensure_rect_visible(self.viewport, widget.rect, margin);
        }
        true
    }

    /// Draws the clipped content layer and, if scrollable, the scrollbar track and thumb.
    pub fn draw(
        &self,
        canvas: &mut WindowCanvas,
        text: &Text,
        pointer: Option<(f32, f32)>,
        dragging_thumb: bool,
    ) -> Result<(), sdl3::Error> {
        self.draw_with(canvas, pointer, dragging_thumb, |canvas, p| {
            self.content.draw(canvas, text, p)
        })
    }

    /// Draws the clipped content layer and scrollbar onto any render target using a caller-owned
    /// [`TextCache`].
    pub fn draw_cached<T: RenderTarget, C>(
        &self,
        canvas: &mut Canvas<T>,
        cache: &mut TextCache<C>,
        text: &Text,
        pointer: Option<(f32, f32)>,
        dragging_thumb: bool,
    ) -> Result<(), sdl3::Error> {
        self.draw_with(canvas, pointer, dragging_thumb, |canvas, p| {
            self.content.draw_cached(canvas, cache, text, p)
        })
    }

    fn draw_with<T: RenderTarget>(
        &self,
        canvas: &mut Canvas<T>,
        pointer: Option<(f32, f32)>,
        dragging_thumb: bool,
        draw_content: impl FnOnce(&mut Canvas<T>, Option<(f32, f32)>) -> Result<(), sdl3::Error>,
    ) -> Result<(), sdl3::Error> {
        let previous = canvas.clip_rect();
        let clip = intersect_clip(previous, frect_to_clip(self.viewport));
        canvas.set_clip_rect(clip);
        let content_pointer = pointer.filter(|&(x, y)| {
            inside(self.viewport, x, y) && !(self.thumb.is_some() && inside(self.gutter, x, y))
        });
        let drawn = draw_content(canvas, content_pointer);
        canvas.set_clip_rect(previous);
        drawn?;

        if let Some(thumb) = self.thumb {
            let theme = self.content.theme;
            let radius = self.track.w / 2.0;
            let lit = dragging_thumb || pointer.is_some_and(|(x, y)| inside(self.gutter, x, y));
            let mut pen = Shapes::default();
            pen.rounded(self.track, radius, theme.panel);
            pen.rounded(thumb, radius, if lit { theme.ink } else { theme.dim });
            pen.draw(canvas)?;
        }
        Ok(())
    }
}

pub(crate) fn frect_to_clip(r: FRect) -> Rect {
    let x = r.x.floor();
    let y = r.y.floor();
    let w = ((r.x + r.w).ceil() - x).max(1.0) as u32;
    let h = ((r.y + r.h).ceil() - y).max(1.0) as u32;
    Rect::new(x as i32, y as i32, w, h)
}

pub(crate) fn intersect_clip(previous: ClippingRect, next: Rect) -> ClippingRect {
    let prev = match previous {
        ClippingRect::Some(r) => r,
        ClippingRect::Zero => return ClippingRect::Zero,
        ClippingRect::None => return ClippingRect::Some(next),
    };
    let x0 = prev.x().max(next.x());
    let y0 = prev.y().max(next.y());
    let x1 = (prev.x() + prev.width() as i32).min(next.x() + next.width() as i32);
    let y1 = (prev.y() + prev.height() as i32).min(next.y() + next.height() as i32);
    if x1 <= x0 || y1 <= y0 {
        ClippingRect::Zero
    } else {
        ClippingRect::Some(Rect::new(x0, y0, (x1 - x0) as u32, (y1 - y0) as u32))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::widget::{Style, Theme};

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Hit {
        Row(usize),
        Scrollbar,
    }

    #[test]
    fn wheel_and_bounds_clamp_offset() {
        let mut s = ScrollState::new();
        s.set_bounds(200.0, 500.0);
        assert_eq!(s.max_scroll(), 300.0);
        assert!(s.wheel(-2.0, 40.0));
        assert!((s.offset() - 80.0).abs() < 0.01);
        assert!(s.wheel(10.0, 40.0));
        assert_eq!(s.offset(), 0.0);
        assert!(s.scroll_by(999.0));
        assert_eq!(s.offset(), 300.0);
        // Shrinking content clamps offset down.
        s.set_bounds(200.0, 250.0);
        assert_eq!(s.offset(), 50.0);
    }

    #[test]
    fn touch_drag_waits_for_slop_and_moves_content_with_finger() {
        let mut s = ScrollState::new();
        s.set_bounds(200.0, 600.0);
        s.begin_touch(300.0);
        // Movement within slop does not start a drag.
        assert!(!s.move_touch(295.0, 10.0));
        assert_eq!(s.offset(), 0.0);
        assert!(!s.is_touch_dragging());
        // Dragging finger upward (decreasing y) scrolls down (increasing offset).
        assert!(s.move_touch(270.0, 10.0));
        assert!((s.offset() - 30.0).abs() < 0.01);
        assert!(s.move_touch(250.0, 10.0));
        assert!((s.offset() - 50.0).abs() < 0.01);
        assert!(s.end_touch());
        assert!(!s.is_touch_dragging());

        // A tap within slop ends with false.
        s.begin_touch(100.0);
        assert!(!s.move_touch(103.0, 10.0));
        assert!(!s.end_touch());
    }

    #[test]
    fn ensure_visible_and_dpad_focus_auto_scroll() {
        let viewport = FRect::new(0.0, 100.0, 300.0, 150.0);
        let row_h = 50.0;
        let rows = 8;
        let content_h = rows as f32 * row_h;
        let mut state = ScrollState::new();
        state.set_bounds(viewport.h, content_h);

        let build = |scroll: f32, focus: Option<usize>| {
            let mut layer: Layer<Hit> = Layer::new(Scale::tv(1.0), Theme::DARK);
            for i in 0..rows {
                layer.button(
                    FRect::new(0.0, viewport.y + i as f32 * row_h, 260.0, row_h),
                    (&format!("Row {i}"), None),
                    Style::Plain,
                    false,
                    Hit::Row(i),
                );
            }
            layer.restore_focus(focus);
            ScrollView::from_unshifted(viewport, layer, content_h, scroll, Some(Hit::Scrollbar))
        };

        let mut view = build(0.0, Some(2));
        // Row 2 is at bottom of viewport (y=200..250). Moving Down focuses Row 3 (off-screen).
        assert!(view.move_focus(Direction::Down, &mut state));
        assert_eq!(view.content.focus(), Some(3));
        assert!(
            state.offset() > 0.0,
            "should auto-scroll down: {}",
            state.offset()
        );

        // Rebuild at new offset: Row 3 should now lie inside viewport.
        let view = build(state.offset(), view.content.focus());
        let focused = view.content.focused().unwrap();
        assert!(focused.rect.y >= viewport.y);
        assert!(focused.rect.y + focused.rect.h <= viewport.y + viewport.h + 0.01);
    }

    #[test]
    fn scrollbar_thumb_and_hit_clipping() {
        let viewport = FRect::new(10.0, 20.0, 200.0, 100.0);
        let mut layer: Layer<Hit> = Layer::new(Scale::mouse(1.0), Theme::DARK);
        for i in 0..10 {
            layer.button(
                FRect::new(10.0, 20.0 + i as f32 * 40.0, 180.0, 40.0),
                ("", None),
                Style::Plain,
                false,
                Hit::Row(i),
            );
        }
        let view = ScrollView::from_unshifted(viewport, layer, 400.0, 0.0, Some(Hit::Scrollbar));
        assert!(view.thumb.is_some());
        // Row 0 is inside viewport.
        assert_eq!(view.hit(50.0, 35.0), Some(Hit::Row(0)));
        // Row 5 is below viewport -> clipped out!
        assert_eq!(view.hit(50.0, 235.0), None);
        // Clicking the scrollbar gutter hits Scrollbar.
        assert_eq!(view.hit(205.0, 50.0), Some(Hit::Scrollbar));

        let mut state = ScrollState::new();
        state.set_bounds(viewport.h, 400.0);
        assert!(state.scroll_to_thumb_y(
            view.track,
            view.track.y + view.track.h,
            view.min_thumb_h()
        ));
        assert!((state.offset() - 300.0).abs() < 0.01);
    }
}
