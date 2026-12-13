//! Multi-size text drawing with automatic font discovery, CJK/Thai fallbacks, character
//! stand-ins, texture caching, and SDL debug-font fallback.

use std::borrow::Cow;
use std::cell::RefCell;
use std::path::{Path, PathBuf};

use sdl3::pixels::Color;
use sdl3::render::{Canvas, FRect, RenderTarget, WindowCanvas};
use sdl3::ttf::{Font, Sdl3TtfContext};
use sdl3::video::WindowContext;

use crate::cache::{Ink, TextCache};
use crate::debug_font::draw_debug_text_scaled;
use crate::font::{
    MAX_FALLBACKS, TextError, attach_fallbacks, disable_kerning, find_fallback_fonts, open_font,
    primary_candidates,
};

/// The debug font's glyph size, in pixels at scale 1.
const GLYPH: f32 = 8.0;

/// How much the debug font is scaled when it stands in for the main size.
const DEBUG_SCALE: f32 = 2.0;

/// How much the debug font is scaled when it stands in for the small or tiny size.
const SMALL_DEBUG_SCALE: f32 = 1.0;

/// Small size relative to the main size.
const SMALL: f32 = 0.7;

/// Tiny size relative to the main size, for compact labels on small buttons.
const TINY: f32 = 0.55;

fn file_name(path: &Path) -> Cow<'_, str> {
    path.file_name()
        .map_or_else(|| path.to_string_lossy(), |name| name.to_string_lossy())
}

/// Why no TrueType font loaded, so [`Text`] fell back to SDL's debug font.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FontProblem {
    /// `SDL_ttf` failed to initialize.
    TtfFailed(String),
    /// No font file was found, or none loaded.
    NoFont,
}

/// Draws text in a primary size plus [`Text::small`] and [`Text::tiny`], backed by [`TextCache`]
/// with automatic fallback to SDL's built-in 8×8 debug font.
pub struct Text {
    font: Option<Font<'static>>,
    debug_scale: f32,
    small: Option<Box<Text>>,
    tiny: Option<Box<Text>>,
    stand_ins: Vec<(char, char)>,
    cache: RefCell<Option<TextCache<WindowContext>>>,
    /// Fallback faces kept alive for as long as `font` references them; declared last so they drop
    /// after `font`.
    fallbacks: Vec<Font<'static>>,
}

impl std::fmt::Debug for Text {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Text")
            .field("font", &self.font.is_some())
            .field("debug_scale", &self.debug_scale)
            .field("small", &self.small)
            .field("tiny", &self.tiny)
            .field("fallbacks", &self.fallbacks.len())
            .field("cached", &self.cache.borrow().as_ref().map(TextCache::len))
            .finish()
    }
}

impl Text {
    /// Loads the first usable font at `px` pixels high (`preferred` tried before platform
    /// defaults), along with its `small` and `tiny` sizes and CJK/Thai fallbacks.
    ///
    /// Falls back to [`Text::debug`] and reports the [`FontProblem`] when no font can be loaded.
    #[must_use]
    pub fn system(px: f32, preferred: Option<PathBuf>) -> (Self, Option<FontProblem>) {
        let ttf = match sdl3::ttf::init() {
            Ok(ttf) => ttf,
            Err(e) => {
                return (Self::debug(), Some(FontProblem::TtfFailed(e.to_string())));
            }
        };
        let tried = primary_candidates(preferred.as_deref(), None);
        let behind = find_fallback_fonts(None, MAX_FALLBACKS);
        for path in &tried {
            if !path.is_file() {
                continue;
            }
            match ttf.load_font(path, px) {
                Ok(mut font) => {
                    disable_kerning(&mut font);
                    let names: Vec<_> = behind.iter().map(|p| file_name(p)).collect();
                    tracing::info!(font = %path.display(), fallbacks = ?names, "font loaded");
                    let fallbacks = attach_fallbacks(&ttf, &mut font, &behind, px);
                    let small = match ttf.load_font(path, px * SMALL) {
                        Ok(mut small) => {
                            disable_kerning(&mut small);
                            let fallbacks = attach_fallbacks(&ttf, &mut small, &behind, px * SMALL);
                            Self::sized(Some(small), SMALL_DEBUG_SCALE, None, fallbacks)
                        }
                        Err(e) => {
                            tracing::warn!(font = %path.display(), "small size refused: {e}");
                            Self::sized(None, SMALL_DEBUG_SCALE, None, Vec::new())
                        }
                    };
                    let tiny = match ttf.load_font(path, px * TINY) {
                        Ok(mut tiny) => {
                            disable_kerning(&mut tiny);
                            let fallbacks = attach_fallbacks(&ttf, &mut tiny, &behind, px * TINY);
                            Self::sized(Some(tiny), SMALL_DEBUG_SCALE, None, fallbacks)
                        }
                        Err(e) => {
                            tracing::warn!(font = %path.display(), "tiny size refused: {e}");
                            Self::sized(None, SMALL_DEBUG_SCALE, None, Vec::new())
                        }
                    };
                    let mut text = Self::sized(Some(font), DEBUG_SCALE, Some(small), fallbacks);
                    text.tiny = Some(Box::new(tiny));
                    return (text, None);
                }
                Err(e) => tracing::warn!(font = %path.display(), "font refused: {e}"),
            }
        }
        (Self::debug(), Some(FontProblem::NoFont))
    }

    /// Loads `path` at `px` pixels high with `fallbacks` attached behind it, along with its
    /// [`Text::small`] and [`Text::tiny`] sizes, using an existing `SDL_ttf` context.
    pub fn load(
        ttf: &Sdl3TtfContext,
        path: &Path,
        fallbacks: &[PathBuf],
        px: f32,
    ) -> Result<Self, TextError> {
        let open = |size: f32| -> Result<(Font<'static>, Vec<Font<'static>>), TextError> {
            let mut font = open_font(ttf, path, size)?;
            let behind = attach_fallbacks(ttf, &mut font, fallbacks, size);
            Ok((font, behind))
        };
        let (font, main_fallbacks) = open(px)?;
        let (small_font, small_fallbacks) = open(px * SMALL)?;
        let (tiny_font, tiny_fallbacks) = open(px * TINY)?;
        let small = Self::sized(Some(small_font), SMALL_DEBUG_SCALE, None, small_fallbacks);
        let tiny = Self::sized(Some(tiny_font), SMALL_DEBUG_SCALE, None, tiny_fallbacks);
        let mut text = Self::sized(Some(font), DEBUG_SCALE, Some(small), main_fallbacks);
        text.tiny = Some(Box::new(tiny));
        Ok(text)
    }

    /// SDL's built-in 8×8 debug font, scaled (ASCII only).
    #[must_use]
    pub fn debug() -> Self {
        Self::sized(
            None,
            DEBUG_SCALE,
            Some(Self::sized(None, SMALL_DEBUG_SCALE, None, Vec::new())),
            Vec::new(),
        )
    }

    fn sized(
        font: Option<Font<'static>>,
        debug_scale: f32,
        small: Option<Self>,
        fallbacks: Vec<Font<'static>>,
    ) -> Self {
        Self {
            font,
            debug_scale,
            small: small.map(Box::new),
            tiny: None,
            stand_ins: Vec::new(),
            cache: RefCell::new(None),
            fallbacks,
        }
    }

    /// Replaces `missing` with `with` across all sizes whenever the loaded font lacks `missing`.
    /// The debug font lacks every character it is given.
    #[must_use]
    pub fn stand_in(mut self, missing: char, with: char) -> Self {
        let lacks = self
            .font
            .as_ref()
            .is_none_or(|f| f.find_glyph(missing).is_none());
        if lacks {
            self.stand_ins.push((missing, with));
        }
        self.small = self
            .small
            .map(|small| Box::new(small.stand_in(missing, with)));
        self.tiny = self.tiny.map(|tiny| Box::new(tiny.stand_in(missing, with)));
        self
    }

    /// The smaller size of this font. A small size's own `small` is itself.
    #[must_use]
    pub fn small(&self) -> &Self {
        self.small.as_deref().unwrap_or(self)
    }

    /// The smallest size of this font; falls back to [`Text::small`] when no tiny size was loaded.
    #[must_use]
    pub fn tiny(&self) -> &Self {
        self.tiny.as_deref().unwrap_or_else(|| self.small())
    }

    /// Line height in pixels.
    #[must_use]
    pub fn line_height(&self) -> f32 {
        match &self.font {
            Some(font) => font.height() as f32,
            None => GLYPH * self.debug_scale,
        }
    }

    /// Whether any string rendered in this size contained a CJK character.
    #[must_use]
    pub fn saw_cjk(&self) -> bool {
        self.cache.borrow().as_ref().is_some_and(TextCache::saw_cjk)
    }

    fn drawable<'a>(&self, text: &'a str) -> Cow<'a, str> {
        let mut text = Cow::Borrowed(text);
        for &(missing, with) in &self.stand_ins {
            if text.contains(missing) {
                text = Cow::Owned(text.replace(missing, with.encode_utf8(&mut [0; 4])));
            }
        }
        text
    }

    /// Width of `text` in pixels.
    #[must_use]
    pub fn width(&self, text: &str) -> f32 {
        let text = &*self.drawable(text);
        match &self.font {
            Some(font) if !text.is_empty() => font.size_of(text).map_or(0.0, |(w, _)| w as f32),
            Some(_) => 0.0,
            None => text.chars().count() as f32 * GLYPH * self.debug_scale,
        }
    }

    /// Draws `text` with its top left at `(x, y)`.
    pub fn draw(
        &self,
        canvas: &mut WindowCanvas,
        text: &str,
        x: f32,
        y: f32,
        color: Color,
    ) -> Result<(), sdl3::Error> {
        self.draw_scaled(canvas, text, x, y, color, 1.0)
    }

    /// Draws `text` with its top left at `(x, y)` onto any render target using a caller-owned
    /// [`TextCache`].
    ///
    /// Does not call [`TextCache::begin_frame`]; the caller advances the cache once per frame.
    pub fn draw_cached<T: RenderTarget, C>(
        &self,
        canvas: &mut Canvas<T>,
        cache: &mut TextCache<C>,
        text: &str,
        x: f32,
        y: f32,
        color: Color,
    ) -> Result<(), sdl3::Error> {
        self.draw_scaled_cached(canvas, cache, text, x, y, color, 1.0)
    }

    /// Draws `text` scaled by `scale` with its top left at `(x, y)`.
    pub fn draw_scaled(
        &self,
        canvas: &mut WindowCanvas,
        text: &str,
        x: f32,
        y: f32,
        color: Color,
        scale: f32,
    ) -> Result<(), sdl3::Error> {
        if text.is_empty() {
            return Ok(());
        }
        if self.font.is_some() {
            let mut slot = self.cache.borrow_mut();
            let cache = slot.get_or_insert_with(|| TextCache::new(canvas.texture_creator()));
            cache.begin_frame();
            return self.draw_scaled_cached(canvas, cache, text, x, y, color, scale);
        }
        let text = &*self.drawable(text);
        let s = self.debug_scale * scale;
        canvas.set_draw_color(color);
        draw_debug_text_scaled(canvas, text, x, y, s)
    }

    /// Draws `text` scaled by `scale` with its top left at `(x, y)` onto any render target using
    /// a caller-owned [`TextCache`].
    ///
    /// Does not call [`TextCache::begin_frame`]; the caller advances the cache once per frame.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_scaled_cached<T: RenderTarget, C>(
        &self,
        canvas: &mut Canvas<T>,
        cache: &mut TextCache<C>,
        text: &str,
        x: f32,
        y: f32,
        color: Color,
        scale: f32,
    ) -> Result<(), sdl3::Error> {
        if text.is_empty() {
            return Ok(());
        }
        let text = &*self.drawable(text);
        if let Some(font) = &self.font {
            if let Some((texture, w, h, _)) = cache.get(font, text, Ink::plain(color)) {
                return canvas.copy(&*texture, None, FRect::new(x, y, w * scale, h * scale));
            }
            tracing::warn!("text {text:?} not rendered");
        }
        let s = self.debug_scale * scale;
        canvas.set_draw_color(color);
        draw_debug_text_scaled(canvas, text, x, y, s)
    }

    /// Whether [`Text::draw_sideways`] can rotate text (true when a TrueType font is loaded).
    #[must_use]
    pub fn turns(&self) -> bool {
        self.font.is_some()
    }

    /// Draws `text` rotated 90° counterclockwise (reading bottom-to-top) at `scale`, with the
    /// top-left of the rotated box at `(x, y)`. Falls back to [`Text::draw_scaled`] without a
    /// TrueType font.
    pub fn draw_sideways(
        &self,
        canvas: &mut WindowCanvas,
        text: &str,
        x: f32,
        y: f32,
        color: Color,
        scale: f32,
    ) -> Result<(), sdl3::Error> {
        if self.font.is_none() || text.is_empty() {
            return self.draw_scaled(canvas, text, x, y, color, scale);
        }
        let mut slot = self.cache.borrow_mut();
        let cache = slot.get_or_insert_with(|| TextCache::new(canvas.texture_creator()));
        cache.begin_frame();
        self.draw_sideways_cached(canvas, cache, text, x, y, color, scale)
    }

    /// Draws `text` rotated 90° counterclockwise (reading bottom-to-top) at `scale` onto any render
    /// target using a caller-owned [`TextCache`].
    ///
    /// Does not call [`TextCache::begin_frame`]; the caller advances the cache once per frame.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_sideways_cached<T: RenderTarget, C>(
        &self,
        canvas: &mut Canvas<T>,
        cache: &mut TextCache<C>,
        text: &str,
        x: f32,
        y: f32,
        color: Color,
        scale: f32,
    ) -> Result<(), sdl3::Error> {
        let Some(font) = self.font.as_ref().filter(|_| !text.is_empty()) else {
            return self.draw_scaled_cached(canvas, cache, text, x, y, color, scale);
        };
        let text = &*self.drawable(text);
        if let Some((texture, w, h, _)) = cache.get(font, text, Ink::plain(color)) {
            let (w, h) = (w * scale, h * scale);
            let (cx, cy) = (x + h / 2.0, y + w / 2.0);
            let unturned = FRect::new(cx - w / 2.0, cy - h / 2.0, w, h);
            return canvas.copy_ex(&*texture, None, unturned, -90.0, None, false, false);
        }
        tracing::warn!("text {text:?} not rendered");
        self.draw_scaled_cached(canvas, cache, text, x, y, color, scale)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stand_in_replaces_missing_character_in_all_sizes() {
        let text = Text::debug().stand_in('\u{2006}', ' ');
        assert_eq!(text.drawable("a\u{2006}b"), "a b");
        assert_eq!(text.small().drawable("a\u{2006}b"), "a b");
        assert_eq!(text.tiny().drawable("a\u{2006}b"), "a b");
        assert!(matches!(text.drawable("ab"), Cow::Borrowed(_)));
        assert_eq!(Text::debug().drawable("a\u{2006}b"), "a\u{2006}b");
    }

    #[test]
    fn debug_font_does_not_turn_and_measures_fixed_width() {
        let text = Text::debug();
        assert!(!text.turns());
        assert_eq!(text.line_height(), 16.0);
        assert_eq!(text.small().line_height(), 8.0);
        assert_eq!(text.width("abc"), 48.0);
        assert_eq!(text.small().width("abc"), 24.0);
    }
}
