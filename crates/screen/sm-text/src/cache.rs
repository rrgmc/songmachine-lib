//! Measurement, outline composition, texture caching, and drawing for SDL3_ttf fonts.

use std::borrow::Cow;
use std::collections::HashMap;

use sdl3::pixels::{Color, PixelFormat};
use sdl3::render::{BlendMode, Canvas, FRect, RenderTarget, Texture, TextureCreator};
use sdl3::surface::Surface;
use sdl3::ttf::Font;

use crate::font::needs_cjk;

/// Where the x boundaries of a line's syllables fall.
#[derive(Debug, Clone, PartialEq)]
pub struct LineMetrics {
    /// Total width in pixels.
    pub width: f32,
    /// Height in pixels.
    pub height: f32,
    /// One entry per syllable boundary: `offsets[i]` is where syllable `i` starts, and the last
    /// entry is the end of the line. Always `syllables.len() + 1` long.
    pub offsets: Vec<f32>,
}

impl LineMetrics {
    /// The x position the highlight should have reached.
    ///
    /// `syllable` indexes the syllable being sung and `progress` is how far through it, `0.0..=1.0`.
    #[must_use]
    pub fn wipe_x(&self, syllable: Option<usize>, progress: f32) -> f32 {
        let Some(index) = syllable else {
            return 0.0;
        };
        let start = self.offsets.get(index).copied().unwrap_or(0.0);
        let end = self.offsets.get(index + 1).copied().unwrap_or(self.width);
        start + (end - start) * progress.clamp(0.0, 1.0)
    }
}

/// Strips interior NUL bytes so SDL3_ttf never panics building a C string.
pub(crate) fn strip_nul(text: &str) -> Cow<'_, str> {
    if text.contains('\0') {
        Cow::Owned(text.replace('\0', ""))
    } else {
        Cow::Borrowed(text)
    }
}

/// Measures a line and the position of every syllable boundary within it.
///
/// Prefixes are measured rather than individual syllables so boundaries match how the full string
/// draws.
#[must_use]
pub fn measure_line(font: &Font<'static>, syllables: &[&str]) -> LineMetrics {
    let mut offsets = Vec::with_capacity(syllables.len() + 1);
    let mut prefix = String::new();
    offsets.push(0.0);

    let mut height = f32::from(font.height() as i16);
    for syllable in syllables {
        prefix.push_str(&strip_nul(syllable));
        match font.size_of(&prefix) {
            Ok((width, h)) => {
                offsets.push(width as f32);
                height = height.max(h as f32);
            }
            Err(_) => offsets.push(offsets.last().copied().unwrap_or(0.0)),
        }
    }
    let width = offsets.last().copied().unwrap_or(0.0);
    LineMetrics {
        width,
        height,
        offsets,
    }
}

/// Picks the first width in `widths` (largest first) that fits within `available`, or the last
/// index when none fits.
#[must_use]
pub fn first_fitting(widths: &[f32], available: f32) -> usize {
    widths
        .iter()
        .position(|&width| width <= available)
        .unwrap_or(widths.len().saturating_sub(1))
}

/// How text is positioned horizontally relative to a given x coordinate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Align {
    /// `x` is the left edge.
    Left,
    /// `x` is the center.
    Center,
    /// `x` is the right edge.
    Right,
}

impl Align {
    /// Returns the left edge for a run of `width` pixels aligned to `x`.
    #[must_use]
    pub fn left_edge(self, x: f32, width: f32) -> f32 {
        match self {
            Self::Left => x,
            Self::Center => x - width / 2.0,
            Self::Right => x - width,
        }
    }
}

/// Frees a texture explicitly under `unsafe_textures`.
#[expect(
    unsafe_code,
    reason = "Texture::destroy is unsafe only because it must precede its Canvas; callers invoke \
              this while the owning renderer is alive"
)]
fn free_texture(texture: Texture) {
    // SAFETY: called while the renderer that created this texture is alive.
    unsafe { texture.destroy() }
}

/// The `ARGB8888` pixel format used for CPU surface composition.
#[must_use]
pub fn argb8888() -> Option<PixelFormat> {
    PixelFormat::try_from(sdl3::sys::pixels::SDL_PIXELFORMAT_ARGB8888).ok()
}

/// Alpha channel index in little-endian `ARGB8888`.
const ALPHA: usize = 3;

/// A tightly packed 4-byte-per-pixel image in memory (`ARGB8888` byte order).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bitmap {
    /// Pixels across.
    pub width: usize,
    /// Pixels down.
    pub height: usize,
    /// `width * height * 4` bytes.
    pub pixels: Vec<u8>,
}

impl Bitmap {
    /// A fully transparent image of `width` by `height`.
    #[must_use]
    pub fn transparent(width: usize, height: usize) -> Self {
        Self {
            width,
            height,
            pixels: vec![0; width * height * 4],
        }
    }

    /// One pixel's four bytes, or `None` outside the bounds.
    #[must_use]
    pub fn at(&self, x: usize, y: usize) -> Option<&[u8]> {
        if x >= self.width || y >= self.height {
            return None;
        }
        let start = (y * self.width + x) * 4;
        self.pixels.get(start..start + 4)
    }
}

/// The nine layers of an outlined glyph run: eight surrounding offsets then the fill in the center.
const LAYERS: [(usize, usize); 9] = [
    (0, 0),
    (1, 0),
    (2, 0),
    (0, 1),
    (2, 1),
    (0, 2),
    (1, 2),
    (2, 2),
    (1, 1),
];

fn row_holds_ink(bitmap: &Bitmap, row: usize) -> bool {
    let stride = bitmap.width * 4;
    let start = row * stride;
    let Some(bytes) = bitmap.pixels.get(start..start + stride) else {
        return false;
    };
    bytes
        .as_chunks::<4>()
        .0
        .iter()
        .any(|pixel| pixel[ALPHA] != 0)
}

/// Composes `fill` centered over eight surrounding copies of `ring` spaced by `offset` pixels.
///
/// The returned bitmap is `fill.width + offset * 2` by `fill.height + offset * 2`. Composing at
/// full strength once and modulating alpha on blit ensures translucent text fades uniformly
/// instead of letting overlapping ring passes darken the glyph interior.
#[must_use]
pub fn compose_outlined(fill: &Bitmap, ring: &Bitmap, offset: usize) -> Bitmap {
    let mut composed = Bitmap::transparent(fill.width + offset * 2, fill.height + offset * 2);
    let source_width = fill.width;
    let source_height = fill.height;

    let inked: Vec<bool> = (0..source_height)
        .map(|row| row_holds_ink(fill, row) || row_holds_ink(ring, row))
        .collect();

    for y in 0..composed.height {
        let rows: [Option<usize>; 3] = std::array::from_fn(|dy| {
            y.checked_sub(dy * offset)
                .filter(|row| *row < source_height && inked[*row])
                .map(|row| row * source_width)
        });
        if rows.iter().all(Option::is_none) {
            continue;
        }

        for x in 0..composed.width {
            let columns: [Option<usize>; 3] = std::array::from_fn(|dx| {
                x.checked_sub(dx * offset)
                    .filter(|column| *column < source_width)
            });

            let mut premultiplied = [0.0f32; ALPHA];
            let mut alpha = 0.0f32;

            for (index, (dx, dy)) in LAYERS.iter().enumerate() {
                let (Some(row), Some(column)) = (rows[*dy], columns[*dx]) else {
                    continue;
                };
                let layer = if index + 1 == LAYERS.len() {
                    fill
                } else {
                    ring
                };
                let start = (row + column) * 4;
                let Some(pixel) = layer.pixels.get(start..start + 4) else {
                    continue;
                };
                if pixel[ALPHA] == 0 {
                    continue;
                }
                let source = f32::from(pixel[ALPHA]) / 255.0;
                let kept = 1.0 - source;
                for (channel, accumulated) in premultiplied.iter_mut().enumerate() {
                    *accumulated = f32::from(pixel[channel]) * source + *accumulated * kept;
                }
                alpha = source + alpha * kept;
            }

            if alpha <= 0.0 {
                continue;
            }
            let into = (y * composed.width + x) * 4;
            for (channel, accumulated) in premultiplied.iter_mut().enumerate() {
                composed.pixels[into + channel] =
                    (*accumulated / alpha).round().clamp(0.0, 255.0) as u8;
            }
            composed.pixels[into + ALPHA] = (alpha * 255.0).round() as u8;
        }
    }
    composed
}

fn bitmap_of(surface: &Surface<'_>) -> Option<Bitmap> {
    let surface = surface.convert_format(argb8888()?).ok()?;
    let width = surface.width() as usize;
    let height = surface.height() as usize;
    let pitch = surface.pitch() as usize;
    let mut pixels = Vec::with_capacity(width * height * 4);
    surface.with_lock(|bytes| {
        for row in 0..height {
            let start = row * pitch;
            let end = start + width * 4;
            if end <= bytes.len() {
                pixels.extend_from_slice(&bytes[start..end]);
            }
        }
    });
    (pixels.len() == width * height * 4).then_some(Bitmap {
        width,
        height,
        pixels,
    })
}

/// Visual ink parameters keyed by [`TextCache`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Ink {
    pub(crate) color: Color,
    pub(crate) outline: Color,
    pub(crate) outline_px: i32,
}

impl Ink {
    pub(crate) fn plain(color: Color) -> Self {
        Self {
            color,
            outline: Color::RGBA(0, 0, 0, 0),
            outline_px: 0,
        }
    }
}

fn make_texture<T>(
    creator: &TextureCreator<T>,
    font: &Font<'static>,
    text: &str,
    ink: Ink,
) -> Option<(Texture, f32, f32, f32)> {
    let text = strip_nul(text);
    if text.is_empty() {
        return None;
    }
    let surface = font.render(&text).blended(ink.color).ok()?;
    let width = surface.width() as f32;
    let height = surface.height() as f32;

    let offset = usize::try_from(ink.outline_px).unwrap_or(0);
    let composed = (offset > 0)
        .then(|| {
            let ring = font.render(&text).blended(ink.outline).ok()?;
            let fill = bitmap_of(&surface)?;
            let ring = bitmap_of(&ring)?;
            (fill.width == ring.width && fill.height == ring.height)
                .then(|| compose_outlined(&fill, &ring, offset))
        })
        .flatten();

    let Some(composed) = composed else {
        let texture = creator.create_texture_from_surface(&surface).ok()?;
        return Some((texture, width, height, 0.0));
    };

    let mut pixels = composed.pixels;
    let pitch = u32::try_from(composed.width * 4).ok()?;
    let surface = Surface::from_data(
        &mut pixels,
        u32::try_from(composed.width).ok()?,
        u32::try_from(composed.height).ok()?,
        pitch,
        argb8888()?,
    )
    .ok()?;
    let texture = creator.create_texture_from_surface(&surface).ok()?;
    Some((texture, width, height, offset as f32))
}

/// How a string should look when drawn with [`draw_text`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TextStyle {
    /// Glyph color.
    pub color: Color,
    /// Outline color. Ignored when `outline_scale` is zero.
    pub outline: Color,
    /// Ring thickness as a fraction of the font's point size; zero for no outline.
    pub outline_scale: f32,
    /// Horizontal alignment relative to the draw point.
    pub align: Align,
    /// Opacity multiplier in `0.0..=1.0`.
    pub alpha: f32,
}

impl TextStyle {
    /// Plain text with no outline.
    #[must_use]
    pub fn plain(color: Color, align: Align) -> Self {
        Self {
            color,
            outline: color,
            outline_scale: 0.0,
            align,
            alpha: 1.0,
        }
    }

    /// Outlined text with ring color `outline` and thickness `outline_scale` (fraction of font
    /// size).
    #[must_use]
    pub fn outlined(color: Color, outline: Color, outline_scale: f32, align: Align) -> Self {
        Self {
            color,
            outline,
            outline_scale,
            align,
            alpha: 1.0,
        }
    }

    /// Scales the style's opacity by `alpha` (clamped to `0.0..=1.0`).
    #[must_use]
    pub fn faded(self, alpha: f32) -> Self {
        Self {
            alpha: self.alpha * alpha.clamp(0.0, 1.0),
            ..self
        }
    }

    pub(crate) fn ink(&self, face_px: f32) -> Ink {
        let outline_px = if self.outline_scale > 0.0 {
            ((face_px * self.outline_scale).round() as i32).max(1)
        } else {
            0
        };
        if outline_px > 0 {
            Ink {
                color: self.color,
                outline: self.outline,
                outline_px,
            }
        } else {
            Ink::plain(self.color)
        }
    }

    fn alpha_mod(&self) -> u8 {
        (self.alpha.clamp(0.0, 1.0) * 255.0).round() as u8
    }
}

/// A lyric line and how far the highlight has crossed it.
#[derive(Debug, Clone, Copy)]
pub struct WipedLine<'a> {
    /// The whole line, as one string.
    pub text: &'a str,
    /// Where its syllable boundaries fall.
    pub metrics: &'a LineMetrics,
    /// How far the highlight has reached, in pixels from the start of the line.
    pub wipe_x: f32,
}

/// How a wiped line should look.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WipeStyle {
    /// The not-yet-sung part.
    pub pending: TextStyle,
    /// The already-sung part.
    pub sung: Color,
}

struct Entry {
    texture: Texture,
    width: f32,
    height: f32,
    pad: f32,
    used: u64,
}

impl Entry {
    fn held_px(&self) -> usize {
        let width = self.width + self.pad * 2.0;
        let height = self.height + self.pad * 2.0;
        (width as usize) * (height as usize)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct Key {
    font: usize,
    text: String,
    color: (u8, u8, u8, u8),
    outline: (u8, u8, u8, u8),
    outline_px: i32,
}

/// Bounded LRU cache of rendered text textures, keyed by font address, text, color, and outline.
///
/// **Call [`TextCache::clear`] whenever fonts are rebuilt** so a new `Font` at a reused address
/// cannot hit a stale texture.
///
/// Deliberately has no `Drop` impl: under `unsafe_textures`, `Texture::destroy` requires the
/// owning renderer to still be alive. Call [`TextCache::clear`] while the canvas is alive, or let
/// the renderer free remaining textures when it shuts down.
pub struct TextCache<C> {
    creator: TextureCreator<C>,
    entries: HashMap<Key, Entry>,
    held_px: usize,
    sweep: u64,
    saw_cjk: bool,
    lookup: Key,
}

impl<C> TextCache<C> {
    /// Pixel area budget across all cached textures (4 megapixels, ~16 MB at 32 bpp).
    const BUDGET_PX: usize = 4 * 1024 * 1024;

    /// Creates an empty cache backed by `creator`.
    #[must_use]
    pub fn new(creator: TextureCreator<C>) -> Self {
        Self {
            creator,
            entries: HashMap::new(),
            held_px: 0,
            sweep: 0,
            saw_cjk: false,
            lookup: Key {
                font: 0,
                text: String::new(),
                color: (0, 0, 0, 0),
                outline: (0, 0, 0, 0),
                outline_px: 0,
            },
        }
    }

    /// Marks the start of a frame so eviction orders entries by recency.
    pub fn begin_frame(&mut self) {
        self.sweep = self.sweep.wrapping_add(1);
    }

    /// Number of cached strings currently held.
    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether no textures are currently cached.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Whether any uncached string drawn since the last [`TextCache::clear`] contained a CJK
    /// character.
    #[must_use]
    pub fn saw_cjk(&self) -> bool {
        self.saw_cjk
    }

    fn size_of(&mut self, font: &Font<'static>, text: &str, ink: Ink) -> Option<(f32, f32)> {
        let (_, width, height, _) = self.get(font, text, ink)?;
        Some((width, height))
    }

    pub(crate) fn get(
        &mut self,
        font: &Font<'static>,
        text: &str,
        ink: Ink,
    ) -> Option<(&mut Texture, f32, f32, f32)> {
        self.lookup.font = std::ptr::from_ref(font) as usize;
        self.lookup.color = (ink.color.r, ink.color.g, ink.color.b, ink.color.a);
        self.lookup.outline = (ink.outline.r, ink.outline.g, ink.outline.b, ink.outline.a);
        self.lookup.outline_px = ink.outline_px;
        self.lookup.text.clear();
        self.lookup.text.push_str(text);
        let sweep = self.sweep;

        if !self.entries.contains_key(&self.lookup) {
            self.saw_cjk |= needs_cjk(text);
            let key = self.lookup.clone();
            let (texture, width, height, pad) = make_texture(&self.creator, font, text, ink)?;
            let entry = Entry {
                texture,
                width,
                height,
                pad,
                used: sweep,
            };
            self.held_px += entry.held_px();
            self.entries.insert(key.clone(), entry);
            self.evict_to_budget(&key);
        }

        let entry = self.entries.get_mut(&self.lookup)?;
        entry.used = sweep;
        Some((&mut entry.texture, entry.width, entry.height, entry.pad))
    }

    fn evict_to_budget(&mut self, keep: &Key) {
        while self.held_px > Self::BUDGET_PX {
            let Some(oldest) = self
                .entries
                .iter()
                .filter(|(key, _)| *key != keep)
                .min_by_key(|(_, entry)| entry.used)
                .map(|(key, _)| key.clone())
            else {
                break;
            };
            if let Some(entry) = self.entries.remove(&oldest) {
                self.held_px = self.held_px.saturating_sub(entry.held_px());
                free_texture(entry.texture);
            }
        }
    }

    /// Destroys all cached textures and resets [`TextCache::saw_cjk`].
    pub fn clear(&mut self) {
        for (_, entry) in self.entries.drain() {
            free_texture(entry.texture);
        }
        self.held_px = 0;
        self.saw_cjk = false;
    }
}

/// Draws `text` with `style` at `at`, returning the glyph run width in pixels.
pub fn draw_text<T: RenderTarget, C>(
    canvas: &mut Canvas<T>,
    cache: &mut TextCache<C>,
    font: &Font<'static>,
    text: &str,
    at: (f32, f32),
    style: &TextStyle,
) -> f32 {
    let (x, y) = at;
    let ink = style.ink(font.get_size().unwrap_or_default());
    let Some((width, _)) = cache.size_of(font, text, ink) else {
        return 0.0;
    };
    let left = style.align.left_edge(x, width).round();
    let top = y.round();
    let alpha = style.alpha_mod();

    if let Some((texture, glyphs, height, pad)) = cache.get(font, text, ink) {
        texture.set_blend_mode(BlendMode::Blend);
        texture.set_alpha_mod(alpha);
        let rect = FRect::new(
            left - pad,
            top - pad,
            glyphs + pad * 2.0,
            height + pad * 2.0,
        );
        let _ = canvas.copy(&*texture, None, rect);
    }
    width
}

/// Draws a line with the sung portion clipped over the pending portion in a second color.
pub fn draw_wiped_line<T: RenderTarget, C>(
    canvas: &mut Canvas<T>,
    cache: &mut TextCache<C>,
    font: &Font<'static>,
    line: &WipedLine<'_>,
    at: (f32, f32),
    style: &WipeStyle,
) {
    let (x, y) = at;
    let left = style.pending.align.left_edge(x, line.metrics.width).round();
    let top = y.round();
    let alpha = style.pending.alpha_mod();

    let pending = TextStyle {
        align: Align::Left,
        ..style.pending
    };
    draw_text(canvas, cache, font, line.text, (left, top), &pending);

    let wipe = line.wipe_x.clamp(0.0, line.metrics.width);
    if wipe <= 0.0 {
        return;
    }
    let Some((sung, width, height, _)) = cache.get(font, line.text, Ink::plain(style.sung)) else {
        return;
    };
    sung.set_blend_mode(BlendMode::Blend);
    sung.set_alpha_mod(alpha);
    let source = FRect::new(0.0, 0.0, wipe.min(width), height);
    let destination = FRect::new(left, top, wipe.min(width), height);
    let _ = canvas.copy(&*sung, source, destination);
}

#[cfg(test)]
mod tests {
    use super::*;

    const LADDER: [f32; 4] = [1200.0, 960.0, 780.0, 600.0];

    #[test]
    fn strip_nul_borrows_clean_strings_and_removes_nuls() {
        assert!(matches!(strip_nul("plain words"), Cow::Borrowed(_)));
        assert_eq!(strip_nul("%SOL\0"), "%SOL");
        assert_eq!(strip_nul("\0\0"), "");
        assert_eq!(strip_nul("não  é\tsó"), "não  é\tsó");
    }

    #[test]
    fn first_fitting_selects_widest_fitting_or_last() {
        assert_eq!(first_fitting(&LADDER, 1920.0), 0);
        assert_eq!(first_fitting(&LADDER, 1200.0), 0);
        assert_eq!(first_fitting(&LADDER, 1000.0), 1);
        assert_eq!(first_fitting(&LADDER, 800.0), 2);
        assert_eq!(first_fitting(&LADDER, 700.0), 3);
        assert_eq!(first_fitting(&LADDER, 10.0), 3);
        assert_eq!(first_fitting(&LADDER, 0.0), 3);
        assert_eq!(first_fitting(&[500.0], 1000.0), 0);
        assert_eq!(first_fitting(&[500.0], 100.0), 0);
        assert_eq!(first_fitting(&[], 100.0), 0);
    }

    #[test]
    fn wipe_x_interpolates_and_clamps() {
        let metrics = LineMetrics {
            width: 300.0,
            height: 40.0,
            offsets: vec![0.0, 100.0, 200.0, 300.0],
        };
        assert_eq!(metrics.wipe_x(None, 0.9), 0.0);
        assert_eq!(metrics.wipe_x(Some(0), 0.0), 0.0);
        assert_eq!(metrics.wipe_x(Some(0), 0.5), 50.0);
        assert_eq!(metrics.wipe_x(Some(1), 0.5), 150.0);
        assert_eq!(metrics.wipe_x(Some(2), 1.0), 300.0);
        assert_eq!(metrics.wipe_x(Some(99), 1.0), 300.0);
        assert_eq!(metrics.wipe_x(Some(0), -5.0), 0.0);
        assert_eq!(metrics.wipe_x(Some(0), 5.0), 100.0);
    }

    #[test]
    fn alignment_places_left_edge() {
        assert_eq!(Align::Left.left_edge(100.0, 40.0), 100.0);
        assert_eq!(Align::Center.left_edge(100.0, 40.0), 80.0);
        assert_eq!(Align::Right.left_edge(100.0, 40.0), 60.0);
    }

    fn block(width: usize, height: usize, color: [u8; 3]) -> Bitmap {
        let mut bitmap = Bitmap::transparent(width, height);
        for pixel in bitmap.pixels.as_chunks_mut::<4>().0 {
            pixel[..ALPHA].copy_from_slice(&color);
            pixel[ALPHA] = 255;
        }
        bitmap
    }

    fn speckled(width: usize, height: usize, color: [u8; 3], seed: u64) -> Bitmap {
        let mut bitmap = Bitmap::transparent(width, height);
        let mut state = seed | 1;
        for (index, pixel) in bitmap.pixels.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            let roll = (state >> 33) as usize;
            if (index / width) % 5 >= 3 || roll.is_multiple_of(3) {
                continue;
            }
            pixel[..ALPHA].copy_from_slice(&color);
            pixel[ALPHA] = u8::try_from(roll % 256).unwrap_or(255);
        }
        bitmap
    }

    fn compose_reference(fill: &Bitmap, ring: &Bitmap, offset: usize) -> Bitmap {
        let mut composed = Bitmap::transparent(fill.width + offset * 2, fill.height + offset * 2);
        for y in 0..composed.height {
            for x in 0..composed.width {
                let mut premultiplied = [0.0f32; ALPHA];
                let mut alpha = 0.0f32;
                for (index, (dx, dy)) in LAYERS.iter().enumerate() {
                    let layer = if index + 1 == LAYERS.len() {
                        fill
                    } else {
                        ring
                    };
                    let (Some(sx), Some(sy)) =
                        (x.checked_sub(dx * offset), y.checked_sub(dy * offset))
                    else {
                        continue;
                    };
                    let Some(pixel) = layer.at(sx, sy) else {
                        continue;
                    };
                    let source = f32::from(pixel[ALPHA]) / 255.0;
                    if source <= 0.0 {
                        continue;
                    }
                    let kept = 1.0 - source;
                    for (channel, accumulated) in premultiplied.iter_mut().enumerate() {
                        *accumulated = f32::from(pixel[channel]) * source + *accumulated * kept;
                    }
                    alpha = source + alpha * kept;
                }
                if alpha <= 0.0 {
                    continue;
                }
                let into = (y * composed.width + x) * 4;
                for (channel, accumulated) in premultiplied.iter().enumerate() {
                    composed.pixels[into + channel] =
                        (accumulated / alpha).round().clamp(0.0, 255.0) as u8;
                }
                composed.pixels[into + ALPHA] = (alpha * 255.0).round() as u8;
            }
        }
        composed
    }

    #[test]
    fn compose_outlined_grows_by_ring_and_places_fill_over_ring() {
        const FILL: [u8; 3] = [0xEC, 0xEF, 0xF4];
        const OUTLINE: [u8; 3] = [0x08, 0x0A, 0x10];
        let composed = compose_outlined(&block(3, 3, FILL), &block(3, 3, OUTLINE), 1);
        assert_eq!((composed.width, composed.height), (5, 5));
        assert_eq!(&composed.at(2, 2).unwrap()[..ALPHA], &FILL);
        assert_eq!(&composed.at(0, 0).unwrap()[..ALPHA], &OUTLINE);
    }

    #[test]
    fn compose_outlined_matches_reference_byte_for_byte() {
        for (width, height, offset, seed) in [
            (1, 1, 1, 7),
            (3, 3, 1, 11),
            (17, 9, 2, 23),
            (32, 24, 3, 41),
            (9, 17, 1, 97),
            (40, 13, 4, 131),
        ] {
            let fill = speckled(width, height, [0xEC, 0xEF, 0xF4], seed);
            let ring = speckled(width, height, [0x08, 0x0A, 0x10], seed ^ 0xABCD);
            assert_eq!(
                compose_outlined(&fill, &ring, offset),
                compose_reference(&fill, &ring, offset)
            );
        }
    }

    #[test]
    fn empty_run_composes_to_transparent() {
        let empty = Bitmap::transparent(24, 10);
        let composed = compose_outlined(&empty, &empty, 2);
        assert_eq!((composed.width, composed.height), (28, 14));
        assert!(composed.pixels.iter().all(|&b| b == 0));
    }

    #[test]
    fn text_style_opacity_and_outline_ink() {
        let color = Color::RGB(0xEC, 0xEF, 0xF4);
        let outline = Color::RGB(0x08, 0x0A, 0x10);
        let plain = TextStyle::plain(color, Align::Left);
        assert_eq!(plain.alpha_mod(), 255);
        assert_eq!(plain.faded(0.6).alpha_mod(), 153);
        assert_eq!(plain.faded(0.0).alpha_mod(), 0);
        assert_eq!(plain.faded(1.0), plain);

        let ringed = TextStyle::outlined(color, outline, 0.06, Align::Left);
        assert_eq!(plain.ink(60.0).outline_px, 0);
        assert!(ringed.ink(60.0).outline_px > ringed.ink(20.0).outline_px);
        assert!(ringed.ink(10.0).outline_px >= 1);
    }
}
