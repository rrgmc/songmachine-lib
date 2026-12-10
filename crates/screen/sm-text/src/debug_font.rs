//! Scaled drawing of SDL's built-in 8×8 debug font, preserving viewport and clip state.

use sdl3::pixels::Color;
use sdl3::rect::Rect;
use sdl3::render::{Canvas, ClippingRect, FPoint, RenderTarget};

/// Draws `text` in SDL's debug font `scale` times its size, its top left at `(x, y)` in the
/// current viewport's pixels, in the draw color already set.
///
/// SDL3 multiplies the viewport's origin and the clip rectangle by the render scale, so a plain
/// `set_scale` inside a viewport that does not start at the window's corner draws the text
/// `origin × (scale - 1)` pixels away from where it was meant. This draws with no viewport, in
/// the window's pixels, and restores the viewport and clip afterwards.
pub fn draw_debug_text_scaled<T: RenderTarget>(
    canvas: &mut Canvas<T>,
    text: &str,
    x: f32,
    y: f32,
    scale: f32,
) -> Result<(), sdl3::Error> {
    with_debug_scale(canvas, scale, |canvas, (ox, oy)| {
        canvas.draw_debug_text(text, FPoint::new((ox + x) / scale, (oy + y) / scale))
    })
}

/// Runs `draw` with the render scale at `scale`, no viewport and the clip adjusted, handing it the
/// viewport's origin in window pixels.
fn with_debug_scale<T: RenderTarget>(
    canvas: &mut Canvas<T>,
    scale: f32,
    draw: impl FnOnce(&mut Canvas<T>, (f32, f32)) -> Result<(), sdl3::Error>,
) -> Result<(), sdl3::Error> {
    let viewport = canvas.viewport();
    let clip = canvas.clip_rect();
    let (ox, oy) = (viewport.x() as f32, viewport.y() as f32);
    let moved = ox != 0.0 || oy != 0.0;
    let scaled = |r: Rect| {
        let left = ((ox + r.x() as f32) / scale).floor();
        let top = ((oy + r.y() as f32) / scale).floor();
        let right = ((ox + r.x() as f32 + r.width() as f32) / scale).ceil();
        let bottom = ((oy + r.y() as f32 + r.height() as f32) / scale).ceil();
        Rect::new(
            left as i32,
            top as i32,
            (right - left).max(1.0) as u32,
            (bottom - top).max(1.0) as u32,
        )
    };
    if moved {
        canvas.set_viewport(None);
    }
    match clip {
        ClippingRect::Some(r) => canvas.set_clip_rect(scaled(r)),
        ClippingRect::None if moved => {
            canvas.set_clip_rect(scaled(Rect::new(0, 0, viewport.width(), viewport.height())))
        }
        _ => {}
    }
    canvas.set_scale(scale, scale)?;
    let drawn = draw(canvas, (ox, oy));
    canvas.set_scale(1.0, 1.0)?;
    if moved {
        canvas.set_viewport(viewport);
    }
    canvas.set_clip_rect(clip);
    drawn
}

/// Debug-font text gathered to be drawn after the shapes under it, all at once.
///
/// SDL's OpenGL ES renderer batches consecutive draws that share a texture, blend mode, viewport,
/// and clip into one driver call. Gathering debug labels keeps shapes in one batch and debug
/// labels in one batch per scale. Buffers are reused across frames via thread-local storage.
#[derive(Debug)]
pub struct DebugTexts {
    text: String,
    items: Vec<DebugText>,
}

#[derive(Debug, Clone, Copy)]
struct DebugText {
    end: usize,
    x: f32,
    y: f32,
    scale: f32,
    color: Color,
}

thread_local! {
    static DEBUG_TEXTS: std::cell::Cell<(String, Vec<DebugText>)> =
        const { std::cell::Cell::new((String::new(), Vec::new())) };
}

impl Default for DebugTexts {
    fn default() -> Self {
        let (mut text, mut items) = DEBUG_TEXTS.take();
        text.clear();
        items.clear();
        Self { text, items }
    }
}

impl Drop for DebugTexts {
    fn drop(&mut self) {
        let kept = DEBUG_TEXTS.take();
        DEBUG_TEXTS.set(if kept.0.capacity() > self.text.capacity() {
            kept
        } else {
            (
                std::mem::take(&mut self.text),
                std::mem::take(&mut self.items),
            )
        });
    }
}

impl DebugTexts {
    /// Adds `text`, its top left at `(x, y)` in the current viewport's pixels, `scale` times the
    /// font's size, in `color`.
    pub fn push(&mut self, text: &str, x: f32, y: f32, scale: f32, color: Color) {
        self.text.push_str(text);
        self.items.push(DebugText {
            end: self.text.len(),
            x,
            y,
            scale,
            color,
        });
    }

    /// Draws what was added, grouped by scale, and clears the buffer.
    pub fn draw<T: RenderTarget>(&mut self, canvas: &mut Canvas<T>) -> Result<(), sdl3::Error> {
        let mut drawn = Ok(());
        let mut scales: Vec<f32> = Vec::new();
        for item in &self.items {
            if !scales.contains(&item.scale) {
                scales.push(item.scale);
            }
        }
        for scale in scales {
            let texts = self.items.iter().enumerate().filter_map(|(i, item)| {
                let start = if i == 0 { 0 } else { self.items[i - 1].end };
                (item.scale == scale).then(|| (&self.text[start..item.end], item))
            });
            let result = with_debug_scale(canvas, scale, |canvas, (ox, oy)| {
                for (text, item) in texts {
                    canvas.set_draw_color(item.color);
                    canvas.draw_debug_text(
                        text,
                        FPoint::new((ox + item.x) / scale, (oy + item.y) / scale),
                    )?;
                }
                Ok(())
            });
            drawn = drawn.and(result);
        }
        self.text.clear();
        self.items.clear();
        drawn
    }
}
