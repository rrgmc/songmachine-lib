//! A QR code encoded once into a grid of modules and drawn as dark runs on a light square.
//!
//! Each horizontal run of dark modules draws as one rectangle, which is roughly a third of the
//! rectangles drawing one per module costs.

use sdl3::pixels::Color;
use sdl3::render::{BlendMode, Canvas, FRect, RenderTarget};

pub use qrcode::EcLevel;

/// Modules of light quiet zone around the code.
///
/// Four is what the specification asks for; two is enough for a camera reading a screen and keeps
/// the modules larger in the same room.
pub const QUIET: usize = 2;

/// A QR code as a grid of dark and light modules.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QrMatrix {
    /// Modules per side.
    pub size: usize,
    /// Row-major, `true` where the module is dark.
    pub modules: Vec<bool>,
}

impl QrMatrix {
    /// Encodes `data` at medium error correction ([`EcLevel::M`]), or `None` if it will not fit
    /// in a QR code.
    #[must_use]
    pub fn encode(data: &str) -> Option<Self> {
        Self::encode_with_level(data, EcLevel::M)
    }

    /// Encodes `data` at error correction `level`, or `None` if it will not fit in a QR code.
    ///
    /// Use [`EcLevel::L`] when maximizing capacity for a screen-displayed code so long payloads
    /// keep larger modules.
    #[must_use]
    pub fn encode_with_level(data: &str, level: EcLevel) -> Option<Self> {
        let code = qrcode::QrCode::with_error_correction_level(data.as_bytes(), level).ok()?;
        let size = code.width();
        let modules = code
            .to_colors()
            .into_iter()
            .map(|color| color == qrcode::Color::Dark)
            .collect();
        Some(Self { size, modules })
    }

    /// Each horizontal run of dark modules, as `(row, first column, length)`.
    ///
    /// A run draws as one rectangle, which is roughly a third of the rectangles one per module
    /// costs.
    pub fn dark_runs(&self) -> impl Iterator<Item = (usize, usize, usize)> + '_ {
        (0..self.size).flat_map(move |row| {
            let line = &self.modules[row * self.size..(row + 1) * self.size];
            let mut column = 0;
            std::iter::from_fn(move || {
                while column < line.len() && !line[column] {
                    column += 1;
                }
                let start = column;
                while column < line.len() && line[column] {
                    column += 1;
                }
                (column > start).then_some((row, start, column - start))
            })
        })
    }

    /// Whether the module at `(x, y)` is dark. Out-of-range positions read as light.
    #[must_use]
    pub fn is_dark(&self, x: usize, y: usize) -> bool {
        if x >= self.size || y >= self.size {
            return false;
        }
        self.modules
            .get(y * self.size + x)
            .copied()
            .unwrap_or(false)
    }

    /// How many whole pixels a module takes in a square `side` pixels wide, quiet zone included,
    /// and at least one.
    #[must_use]
    pub fn cell(&self, side: f32) -> f32 {
        (side / (self.size + 2 * QUIET) as f32).floor().max(1.0)
    }

    /// The side of the square [`QrMatrix::draw`] draws in when given `side` pixels:
    /// [`QrMatrix::cell`] times the module count (including the quiet zone), so it may be slightly
    /// smaller than `side`.
    #[must_use]
    pub fn drawn_side(&self, side: f32) -> f32 {
        self.cell(side) * (self.size + 2 * QUIET) as f32
    }

    /// Draws the code in whole-pixel modules at `(x, y)`, [`QrMatrix::drawn_side`] wide: black on
    /// white with the quiet zone inside the square.
    pub fn draw<T: RenderTarget>(
        &self,
        canvas: &mut Canvas<T>,
        x: f32,
        y: f32,
        side: f32,
    ) -> Result<(), sdl3::Error> {
        let cell = self.cell(side);
        let drawn = self.drawn_side(side);
        let (x, y) = (x.round(), y.round());
        canvas.set_blend_mode(BlendMode::None);
        canvas.set_draw_color(Color::RGB(0xFF, 0xFF, 0xFF));
        canvas.fill_rect(FRect::new(x, y, drawn, drawn))?;
        canvas.set_draw_color(Color::RGB(0, 0, 0));
        let runs: Vec<FRect> = self
            .dark_runs()
            .map(|(row, start, length)| {
                FRect::new(
                    x + (start + QUIET) as f32 * cell,
                    y + (row + QUIET) as f32 * cell,
                    length as f32 * cell,
                    cell,
                )
            })
            .collect();
        canvas.fill_rects(&runs)
    }

    /// Draws the code fitted to the exact `side` by `side` square at `(x, y)` using fractional
    /// module sizes with a 0.5 px overlap so rounding cannot leave hairline gaps.
    pub fn draw_fitted<T: RenderTarget>(
        &self,
        canvas: &mut Canvas<T>,
        x: f32,
        y: f32,
        side: f32,
    ) -> Result<(), sdl3::Error> {
        let modules = self.size + QUIET * 2;
        let cell = side / modules as f32;
        canvas.set_blend_mode(BlendMode::None);
        canvas.set_draw_color(Color::RGB(0xFF, 0xFF, 0xFF));
        canvas.fill_rect(FRect::new(x, y, side, side))?;
        canvas.set_draw_color(Color::RGB(0, 0, 0));
        let runs: Vec<FRect> = self
            .dark_runs()
            .map(|(row, start, length)| {
                FRect::new(
                    x + (start + QUIET) as f32 * cell,
                    y + (row + QUIET) as f32 * cell,
                    length as f32 * cell + 0.5,
                    cell + 0.5,
                )
            })
            .collect();
        canvas.fill_rects(&runs)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_dark_runs_cover_exactly_the_dark_modules() {
        let qr = QrMatrix::encode("https://example.test/0123456789").expect("a short link fits");
        let mut painted = vec![false; qr.modules.len()];
        for (row, start, length) in qr.dark_runs() {
            assert!(length > 0, "a run is never empty");
            for column in start..start + length {
                let at = row * qr.size + column;
                assert!(!painted[at], "runs never overlap");
                painted[at] = true;
            }
        }
        assert_eq!(painted, qr.modules);
        assert!(qr.dark_runs().count() < qr.modules.iter().filter(|dark| **dark).count());
    }

    #[test]
    fn a_link_encodes_and_its_corner_is_dark() {
        for level in [EcLevel::L, EcLevel::M, EcLevel::Q, EcLevel::H] {
            let qr = QrMatrix::encode_with_level("https://example.test/42", level)
                .expect("should encode");
            assert!(qr.size >= 21, "the smallest QR version is 21 modules");
            assert_eq!(qr.modules.len(), qr.size * qr.size);
            assert!(qr.is_dark(0, 0), "the top-left finder pattern");
            assert!(!qr.is_dark(qr.size, 0));
            assert!(!qr.is_dark(0, qr.size));
            assert!(!qr.is_dark(usize::MAX, usize::MAX));
        }
    }

    #[test]
    fn too_much_returns_none_rather_than_panicking() {
        assert_eq!(QrMatrix::encode(&"x".repeat(10_000)), None);
        assert_eq!(
            QrMatrix::encode_with_level(&"x".repeat(10_000), EcLevel::L),
            None
        );
    }

    #[test]
    fn a_module_is_whole_pixels() {
        let qr = QrMatrix::encode_with_level("https://example.test/1", EcLevel::L).unwrap();
        let modules = (qr.size + 2 * QUIET) as f32;
        assert_eq!(qr.cell(modules * 3.0 + 2.0), 3.0);
        assert_eq!(qr.drawn_side(modules * 3.0 + 2.0), modules * 3.0);
        assert_eq!(qr.cell(1.0), 1.0, "never nothing");
    }
}
