//! Measurement, outline composition, texture caching, and drawing for SDL3_ttf fonts.

use std::borrow::Cow;
use std::collections::HashMap;
use std::time::Instant;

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

/// Which source rows hold any ink in either layer: a row holding none is skipped whole.
fn inked_rows(fill: &Bitmap, ring: &Bitmap) -> Vec<bool> {
    (0..fill.height)
        .map(|row| row_holds_ink(fill, row) || row_holds_ink(ring, row))
        .collect()
}

/// Composes scanline `y` of `composed` from `fill` over its ring.
///
/// **Every scanline depends only on the sources, never on another scanline**, which is what lets
/// [`OutlineComposition`] compose a band of them at a time and still produce exactly the bytes
/// [`compose_outlined`] does.
fn compose_row(
    fill: &Bitmap,
    ring: &Bitmap,
    offset: usize,
    inked: &[bool],
    composed: &mut Bitmap,
    y: usize,
) {
    let source_width = fill.width;
    let source_height = fill.height;
    let rows: [Option<usize>; 3] = std::array::from_fn(|dy| {
        y.checked_sub(dy * offset)
            .filter(|row| *row < source_height && inked[*row])
            .map(|row| row * source_width)
    });
    if rows.iter().all(Option::is_none) {
        return;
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

/// Composes `fill` centered over eight surrounding copies of `ring` spaced by `offset` pixels.
///
/// The returned bitmap is `fill.width + offset * 2` by `fill.height + offset * 2`. Composing at
/// full strength once and modulating alpha on blit ensures translucent text fades uniformly
/// instead of letting overlapping ring passes darken the glyph interior.
///
/// **It is bound by its reads, not its arithmetic.** Nine scattered reads a pixel across a
/// megabyte of bitmap is where the time goes: collapsing the eight ring layers into one alpha
/// accumulation was measured byte-identical and saved nothing (11.14 ms against 11.19 ms on a
/// lyric-line-sized run), so integer or fewer-multiply variants will not pay either. What does pay
/// is not doing it on the frame that has to show the text: [`TextCache::prepare`] runs the same
/// composition a band of scanlines at a time, across as many frames as it takes.
#[must_use]
pub fn compose_outlined(fill: &Bitmap, ring: &Bitmap, offset: usize) -> Bitmap {
    let mut composed = Bitmap::transparent(fill.width + offset * 2, fill.height + offset * 2);
    let inked = inked_rows(fill, ring);
    for y in 0..composed.height {
        compose_row(fill, ring, offset, &inked, &mut composed, y);
    }
    composed
}

/// A [`compose_outlined`] in progress, composed a band of scanlines at a time.
///
/// Owns its sources, so it can be carried from one frame to the next. Its result is byte for byte
/// what [`compose_outlined`] returns for the same sources, however the rows are banded.
struct OutlineComposition {
    fill: Bitmap,
    ring: Bitmap,
    offset: usize,
    inked: Vec<bool>,
    composed: Bitmap,
    next_row: usize,
}

impl OutlineComposition {
    /// Starts composing `fill` over `ring`, which must be the same size.
    fn new(fill: Bitmap, ring: Bitmap, offset: usize) -> Self {
        let composed = Bitmap::transparent(fill.width + offset * 2, fill.height + offset * 2);
        let inked = inked_rows(&fill, &ring);
        Self {
            fill,
            ring,
            offset,
            inked,
            composed,
            next_row: 0,
        }
    }

    /// Composes up to `rows` more scanlines, and says whether every one is now composed.
    fn compose_rows(&mut self, rows: usize) -> bool {
        let end = self.next_row.saturating_add(rows).min(self.composed.height);
        for y in self.next_row..end {
            compose_row(
                &self.fill,
                &self.ring,
                self.offset,
                &self.inked,
                &mut self.composed,
                y,
            );
        }
        self.next_row = end;
        self.is_finished()
    }

    fn is_finished(&self) -> bool {
        self.next_row >= self.composed.height
    }

    /// The composed bitmap, composing whatever rows are left first.
    fn into_bitmap(mut self) -> Bitmap {
        self.compose_rows(usize::MAX);
        self.composed
    }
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

/// A built texture: the texture, the glyph run's width and height, and the ring's pad on each side.
type Built = (Texture, f32, f32, f32);

/// What a texture is uploaded from once its pixels are ready.
enum Payload {
    /// The rendered glyph run as it came out of SDL3_ttf, with no ring.
    Plain(Surface<'static>),
    /// The glyph run composed over its ring.
    Outlined(Bitmap),
}

/// Where a [`Build`] has got to. Each stage but `Compose` is one indivisible piece of work.
enum Stage {
    /// Nothing rendered yet.
    Fill,
    /// The fill is rendered; an outlined ink renders its ring next.
    Ring(Surface<'static>),
    /// Both are rendered; the fill's pixels are read out next.
    Read {
        fill: Surface<'static>,
        ring: Surface<'static>,
    },
    /// The fill's pixels are out; the ring's are read next. Two stages rather than one, because
    /// each read-back converts and copies a whole glyph run, and the pair is the longest of the
    /// indivisible stages on a wide line.
    ReadRing {
        fill: Surface<'static>,
        fill_pixels: Bitmap,
        ring: Surface<'static>,
    },
    /// The ring is being composed, a band of scanlines at a time.
    Compose(OutlineComposition),
    /// The pixels are ready to upload.
    Upload(Payload),
    /// The text could not be drawn: it was empty, or SDL refused a step.
    Failed,
}

/// What one [`Build::step`] left behind.
enum Progress {
    /// More stages to go.
    Working,
    /// The texture is finished.
    Built(Built),
    /// The text could not be drawn.
    Failed,
}

/// One cached texture, built in stages so the work can be spread across frames.
///
/// **This is the only way a texture is built**, whether all at once on a cache miss or a stage a
/// frame from [`TextCache::prepare`], so the two cannot come out different. Run to the end without
/// a deadline it does exactly what drawing a missed string always did: render the fill, and for an
/// outlined ink render the ring, read both out, compose them and upload the result. Whatever fails
/// along the outlined path falls back to the plain fill with no pad, as it always has.
struct Build {
    text: String,
    ink: Ink,
    width: f32,
    height: f32,
    stage: Stage,
}

impl Build {
    fn new(text: &str, ink: Ink) -> Self {
        Self {
            text: strip_nul(text).into_owned(),
            ink,
            width: 0.0,
            height: 0.0,
            stage: Stage::Fill,
        }
    }

    fn offset(&self) -> usize {
        usize::try_from(self.ink.outline_px).unwrap_or(0)
    }

    fn failed(&self) -> bool {
        matches!(self.stage, Stage::Failed)
    }

    /// Does one stage, or for a composition as many scanlines as fit before `until`.
    ///
    /// With no `until` a composition runs to its end in one step.
    fn step<T>(
        &mut self,
        creator: &TextureCreator<T>,
        font: &Font<'static>,
        until: Option<Instant>,
    ) -> Progress {
        let stage = std::mem::replace(&mut self.stage, Stage::Failed);
        if let Stage::Upload(payload) = stage {
            return match self.upload(creator, payload) {
                Some(built) => Progress::Built(built),
                None => Progress::Failed,
            };
        }
        self.stage = stage;
        self.prepare_pixels(font, until);
        if self.failed() {
            Progress::Failed
        } else {
            Progress::Working
        }
    }

    /// Does one stage short of the upload, which needs no renderer: everything up to the pixels.
    fn prepare_pixels(&mut self, font: &Font<'static>, until: Option<Instant>) {
        let stage = std::mem::replace(&mut self.stage, Stage::Failed);
        self.stage = match stage {
            Stage::Fill => self.render_fill(font),
            Stage::Ring(fill) => match font.render(&self.text).blended(self.ink.outline) {
                Ok(ring) => Stage::Read { fill, ring },
                Err(_) => Stage::Upload(Payload::Plain(fill)),
            },
            Stage::Read { fill, ring } => match bitmap_of(&fill) {
                Some(fill_pixels) => Stage::ReadRing {
                    fill,
                    fill_pixels,
                    ring,
                },
                None => Stage::Upload(Payload::Plain(fill)),
            },
            Stage::ReadRing {
                fill,
                fill_pixels,
                ring,
            } => match bitmap_of(&ring) {
                Some(ring_pixels)
                    if fill_pixels.width == ring_pixels.width
                        && fill_pixels.height == ring_pixels.height =>
                {
                    Stage::Compose(OutlineComposition::new(
                        fill_pixels,
                        ring_pixels,
                        self.offset(),
                    ))
                }
                _ => Stage::Upload(Payload::Plain(fill)),
            },
            Stage::Compose(mut composition) => {
                match until {
                    None => {
                        composition.compose_rows(usize::MAX);
                    }
                    // A row at a time, asking the clock between rows: a lyric line's row is a
                    // fraction of a millisecond even on a slow device, so the deadline is kept to
                    // within one.
                    Some(until) => while !composition.compose_rows(1) && Instant::now() < until {},
                }
                if composition.is_finished() {
                    Stage::Upload(Payload::Outlined(composition.into_bitmap()))
                } else {
                    Stage::Compose(composition)
                }
            }
            done @ (Stage::Upload(_) | Stage::Failed) => done,
        };
    }

    fn render_fill(&mut self, font: &Font<'static>) -> Stage {
        if self.text.is_empty() {
            return Stage::Failed;
        }
        let Ok(fill) = font.render(&self.text).blended(self.ink.color) else {
            return Stage::Failed;
        };
        self.width = fill.width() as f32;
        self.height = fill.height() as f32;
        if self.offset() > 0 {
            Stage::Ring(fill)
        } else {
            Stage::Upload(Payload::Plain(fill))
        }
    }

    fn upload<T>(&self, creator: &TextureCreator<T>, payload: Payload) -> Option<Built> {
        match payload {
            Payload::Plain(surface) => {
                let texture = creator.create_texture_from_surface(&surface).ok()?;
                Some((texture, self.width, self.height, 0.0))
            }
            Payload::Outlined(composed) => {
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
                Some((texture, self.width, self.height, self.offset() as f32))
            }
        }
    }

    /// Runs every remaining stage now.
    fn finish<T>(&mut self, creator: &TextureCreator<T>, font: &Font<'static>) -> Option<Built> {
        loop {
            match self.step(creator, font, None) {
                Progress::Working => {}
                Progress::Built(built) => return Some(built),
                Progress::Failed => return None,
            }
        }
    }
}

fn make_texture<T>(
    creator: &TextureCreator<T>,
    font: &Font<'static>,
    text: &str,
    ink: Ink,
) -> Option<Built> {
    Build::new(text, ink).finish(creator, font)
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

/// The pixel area a new [`TextCache`] may hold: 4 megapixels, about 16 MB at 32 bpp.
///
/// About two 1080p screens' worth. A cache drawing to a larger screen should be given more with
/// [`TextCache::set_budget_px`], because every string it holds grows with the screen.
pub const DEFAULT_BUDGET_PX: usize = 4 * 1024 * 1024;

/// Bounded LRU cache of rendered text textures, keyed by font address, text, color, and outline.
///
/// **Call [`TextCache::begin_frame`] once a frame.** It is what tells the strings still in use
/// from the ones that are not. Eviction never takes a string used this frame or the one before,
/// so a cache never advanced never evicts anything.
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
    /// How much pixel area the entries may hold before the least recently used go.
    budget_px: usize,
    sweep: u64,
    saw_cjk: bool,
    lookup: Key,
    /// The one string [`TextCache::prepare`] is building ahead of need, if any.
    building: Option<(Key, Build)>,
}

impl<C> TextCache<C> {
    /// Creates an empty cache backed by `creator`, holding up to [`DEFAULT_BUDGET_PX`].
    #[must_use]
    pub fn new(creator: TextureCreator<C>) -> Self {
        Self {
            creator,
            entries: HashMap::new(),
            held_px: 0,
            budget_px: DEFAULT_BUDGET_PX,
            sweep: 0,
            saw_cjk: false,
            lookup: Key {
                font: 0,
                text: String::new(),
                color: (0, 0, 0, 0),
                outline: (0, 0, 0, 0),
                outline_px: 0,
            },
            building: None,
        }
    }

    /// Marks the start of a frame so eviction orders entries by recency.
    pub fn begin_frame(&mut self) {
        self.sweep = self.sweep.wrapping_add(1);
    }

    /// How much pixel area the cache may hold before it evicts.
    #[must_use]
    pub fn budget_px(&self) -> usize {
        self.budget_px
    }

    /// Sets how much pixel area the cache may hold before it evicts.
    ///
    /// **Scale it with the screen.** A string's texture grows with the face it is drawn in, and a
    /// face is sized to the screen, so a budget that holds a frame's strings at 1080p holds about a
    /// quarter of them at 4K. Lowering it evicts nothing until the next string is built.
    pub fn set_budget_px(&mut self, budget_px: usize) {
        self.budget_px = budget_px;
    }

    /// Pixel area the cached textures hold now.
    #[must_use]
    pub fn held_px(&self) -> usize {
        self.held_px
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

    fn look_up(&mut self, font: &Font<'static>, text: &str, ink: Ink) {
        self.lookup.font = std::ptr::from_ref(font) as usize;
        self.lookup.color = (ink.color.r, ink.color.g, ink.color.b, ink.color.a);
        self.lookup.outline = (ink.outline.r, ink.outline.g, ink.outline.b, ink.outline.a);
        self.lookup.outline_px = ink.outline_px;
        self.lookup.text.clear();
        self.lookup.text.push_str(text);
    }

    fn insert(&mut self, key: Key, built: Built) {
        let (texture, width, height, pad) = built;
        let entry = Entry {
            texture,
            width,
            height,
            pad,
            used: self.sweep,
        };
        self.held_px += entry.held_px();
        self.entries.insert(key, entry);
        self.evict_to_budget();
    }

    pub(crate) fn get(
        &mut self,
        font: &Font<'static>,
        text: &str,
        ink: Ink,
    ) -> Option<(&mut Texture, f32, f32, f32)> {
        self.look_up(font, text, ink);
        let sweep = self.sweep;

        if !self.entries.contains_key(&self.lookup) {
            self.saw_cjk |= needs_cjk(text);
            let key = self.lookup.clone();
            // **Needed now, so finished now.** A build [`TextCache::prepare`] started for this very
            // string keeps the stages it has done and runs the rest; anything else is built whole.
            let built = match self.building.take_if(|(building, _)| *building == key) {
                Some((_, mut build)) => build.finish(&self.creator, font),
                None => make_texture(&self.creator, font, text, ink),
            };
            self.insert(key, built?);
        }

        let entry = self.entries.get_mut(&self.lookup)?;
        entry.used = sweep;
        Some((&mut entry.texture, entry.width, entry.height, entry.pad))
    }

    /// Builds what [`draw_text`] will need for `text` in `style`, a stage at a time, until `until`.
    ///
    /// Returns `true` once there is nothing left to do: the texture is cached, or the text cannot
    /// be drawn. Returns `false` when time ran out first; call it again on a later frame with the
    /// same arguments and it carries on where it stopped.
    ///
    /// **This is how a string known ahead of time is kept off the frame that shows it.** An outlined
    /// string of a whole screen's width costs one long composite, which on a slow device is several
    /// frames' worth; here the same work is cut into stages — the fill render, the ring render, the
    /// two read-backs, the composite a band of scanlines at a time, and the upload — and each call
    /// does only as many as fit. The result is the texture drawing would have built: one code path
    /// builds both.
    ///
    /// **One string is built at a time.** Asking for a different one abandons the build in
    /// progress, so a caller with several to prepare asks for them in order and stops at the first
    /// that returns `false`. Drawing a string whose build is in progress finishes it there and then,
    /// keeping the stages already done, so a deadline that came too soon costs no more than not
    /// preparing at all.
    ///
    /// Each call does at least one stage when `until` is still ahead, and a stage is indivisible
    /// except the composite, which stops within a scanline of `until`. So a call can overrun by
    /// one stage. The longest are the two read-backs of the whole glyph run and the upload.
    pub fn prepare(
        &mut self,
        font: &Font<'static>,
        text: &str,
        style: &TextStyle,
        until: Instant,
    ) -> bool {
        let ink = style.ink(font.get_size().unwrap_or_default());
        self.prepare_ink(font, text, ink, until)
    }

    /// [`TextCache::prepare`] for both textures [`draw_wiped_line`] draws: the pending one, then
    /// the sung one.
    ///
    /// The sung texture is not read until the wipe starts, so it is built second.
    pub fn prepare_wiped_line(
        &mut self,
        font: &Font<'static>,
        text: &str,
        style: &WipeStyle,
        until: Instant,
    ) -> bool {
        self.prepare(font, text, &style.pending, until)
            && self.prepare_ink(font, text, Ink::plain(style.sung), until)
    }

    fn prepare_ink(&mut self, font: &Font<'static>, text: &str, ink: Ink, until: Instant) -> bool {
        self.look_up(font, text, ink);
        if let Some(entry) = self.entries.get_mut(&self.lookup) {
            entry.used = self.sweep;
            return true;
        }
        if !matches!(&self.building, Some((key, _)) if *key == self.lookup) {
            self.building = Some((self.lookup.clone(), Build::new(text, ink)));
        }

        loop {
            let Some((_, build)) = self.building.as_mut() else {
                return true;
            };
            // A string that cannot be drawn stays here, so asking again every frame is free.
            if build.failed() {
                return true;
            }
            if Instant::now() >= until {
                return false;
            }
            match build.step(&self.creator, font, Some(until)) {
                Progress::Working | Progress::Failed => {}
                Progress::Built(built) => {
                    if let Some((key, _)) = self.building.take() {
                        self.saw_cjk |= needs_cjk(text);
                        self.insert(key, built);
                    }
                    return true;
                }
            }
        }
    }

    /// Evicts the least recently used strings until the cache is within its budget.
    ///
    /// **Never a string used this frame or the one before**, the one just built included. The
    /// previous frame's strings are the ones this frame has not reached yet: a string built near
    /// the top of a frame used to evict a row drawn further down, which the last frame drew and
    /// this one was about to. A caller that holds a string back until it is built then left that
    /// row off for the frames its rebuild took, and it blinked each time a new string arrived. Over
    /// budget while two frames' strings do not fit is the cheaper fault, and the next string built
    /// once the screen moves on brings it back.
    fn evict_to_budget(&mut self) {
        let sweep = self.sweep;
        while self.held_px > self.budget_px {
            let Some(oldest) = self
                .entries
                .iter()
                .filter(|(_, entry)| sweep.wrapping_sub(entry.used) > 1)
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
        // Keyed by a font address like the entries, so it goes with them.
        self.building = None;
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
    fn composing_in_bands_matches_composing_at_once() {
        for (width, height, offset, seed) in [
            (1, 1, 1, 7),
            (3, 3, 1, 11),
            (17, 9, 2, 23),
            (32, 24, 3, 41),
            (9, 17, 1, 97),
            (40, 13, 4, 131),
            (64, 30, 2, 173),
        ] {
            let fill = speckled(width, height, [0xEC, 0xEF, 0xF4], seed);
            let ring = speckled(width, height, [0x08, 0x0A, 0x10], seed ^ 0xABCD);
            let whole = compose_outlined(&fill, &ring, offset);
            let rows = height + offset * 2;
            // One row, bands that leave a short last band, exactly the height, and more than it.
            for band in [1, 2, 3, 5, 7, rows, rows + 1, usize::MAX] {
                let mut composition = OutlineComposition::new(fill.clone(), ring.clone(), offset);
                let mut calls = 1;
                while !composition.compose_rows(band) {
                    calls += 1;
                }
                assert_eq!(
                    calls,
                    rows.div_ceil(band.min(rows)),
                    "{width}x{height} by {band}"
                );
                assert_eq!(
                    composition.into_bitmap(),
                    whole,
                    "{width}x{height} by {band}"
                );
            }
            // Stopped part way, the rest is composed on the way out.
            let mut composition = OutlineComposition::new(fill.clone(), ring.clone(), offset);
            composition.compose_rows(rows / 2);
            assert_eq!(composition.into_bitmap(), whole, "{width}x{height} half");
        }
    }

    /// The pixels a build would upload, driving it one stage at a time up to the upload.
    fn pixels_of(
        build: &mut Build,
        font: &Font<'static>,
        until: Option<Instant>,
    ) -> (Bitmap, usize) {
        let mut stages = 0;
        while !matches!(build.stage, Stage::Upload(_) | Stage::Failed) {
            build.prepare_pixels(font, until);
            stages += 1;
        }
        let pixels = match &build.stage {
            Stage::Upload(Payload::Outlined(bitmap)) => bitmap.clone(),
            Stage::Upload(Payload::Plain(surface)) => bitmap_of(surface).expect("plain pixels"),
            _ => panic!("the build failed"),
        };
        (pixels, stages)
    }

    /// What a missed string built before builds were staged: kept to agree with.
    fn pixels_at_once(font: &Font<'static>, text: &str, ink: Ink) -> Bitmap {
        let fill = font.render(text).blended(ink.color).expect("fill");
        let fill = bitmap_of(&fill).expect("fill pixels");
        if ink.outline_px == 0 {
            return fill;
        }
        let ring = font.render(text).blended(ink.outline).expect("ring");
        let ring = bitmap_of(&ring).expect("ring pixels");
        compose_outlined(
            &fill,
            &ring,
            usize::try_from(ink.outline_px).expect("offset"),
        )
    }

    /// Needs a real font, so it runs where one can be found and says so where none can.
    #[test]
    fn eviction_never_takes_a_string_this_frame_or_the_last_used() {
        let Some(path) = crate::font::find_font(None, None) else {
            eprintln!("no font on this machine: skipped");
            return;
        };
        let ttf = sdl3::ttf::init().expect("SDL3_ttf");
        let font = crate::font::open_font(&ttf, &path, 48.0).expect("font");
        let format = crate::argb8888().expect("ARGB8888 format");
        let surface = sdl3::surface::Surface::new(64, 64, format).expect("surface");
        let canvas = surface.into_canvas().expect("software canvas");
        let mut cache = TextCache::new(canvas.texture_creator());
        assert_eq!(cache.budget_px(), DEFAULT_BUDGET_PX);
        // Smaller than any one string, so every frame asks for more than the cache may hold.
        cache.set_budget_px(1);
        let style = TextStyle::plain(Color::RGB(0xFF, 0xC8, 0x3C), Align::Left);
        let far = Instant::now() + std::time::Duration::from_secs(60);
        let build = |cache: &mut TextCache<_>, text: &str| {
            assert!(cache.prepare(&font, text, &style, far), "{text} built");
        };

        cache.begin_frame();
        build(&mut cache, "the line being sung");
        build(&mut cache, "the line waiting below it");
        assert_eq!(cache.len(), 2, "both strings this frame asked for are kept");
        assert!(cache.held_px() > cache.budget_px());

        // A new string near the top of the frame, before the rows below it are reached: the two
        // the last frame drew are still kept. This is the eviction that made a waiting row blink.
        cache.begin_frame();
        build(&mut cache, "0:42");
        assert_eq!(cache.len(), 3, "the last frame's strings are kept");
        build(&mut cache, "the line being sung");

        // Two frames on, a string neither frame asked for goes; one the last frame drew stays.
        cache.begin_frame();
        build(&mut cache, "the line after that");
        assert_eq!(cache.len(), 3, "the waiting line goes, the clock stays");
        // Already held, so asking again builds nothing.
        build(&mut cache, "the line being sung");
        assert_eq!(cache.len(), 3);

        cache.begin_frame();
        cache.set_budget_px(DEFAULT_BUDGET_PX);
        build(&mut cache, "a short line");
        assert_eq!(cache.len(), 4, "within budget, nothing goes");
    }

    /// Needs a real font, so it runs where one can be found and says so where none can.
    #[test]
    fn a_staged_build_makes_the_pixels_a_whole_one_does() {
        let Some(path) = crate::font::find_font(None, None) else {
            eprintln!("no font on this machine: skipped");
            return;
        };
        let ttf = sdl3::ttf::init().expect("SDL3_ttf");
        let font = crate::font::open_font(&ttf, &path, 72.0).expect("font");
        let text = "Somewhere over the rainbow";
        let outlined = TextStyle::outlined(
            Color::RGB(0xEC, 0xEF, 0xF4),
            Color::RGB(0x08, 0x0A, 0x10),
            0.06,
            Align::Left,
        )
        .ink(72.0);
        assert!(outlined.outline_px > 1);

        for ink in [outlined, Ink::plain(Color::RGB(0xFF, 0xC8, 0x3C))] {
            let reference = pixels_at_once(&font, text, ink);
            let (whole, _) = pixels_of(&mut Build::new(text, ink), &font, None);
            // A deadline already behind it: one scanline per composite step.
            let (banded, stages) =
                pixels_of(&mut Build::new(text, ink), &font, Some(Instant::now()));
            assert_eq!(whole, reference);
            assert_eq!(banded, reference);
            if ink.outline_px > 0 {
                // Fill, ring and the two read-backs, then a step per scanline.
                assert_eq!(stages, 4 + reference.height);
            }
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
