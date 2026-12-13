//! Vector pictures drawn on a 24-unit grid, sharp at any size with no image assets.

use std::fmt::Debug;

use sdl3::render::{FPoint, FRect};

use crate::color::Rgb;
use crate::shapes::Shapes;

/// A picture that a widget can display: [`Glyph`], or an application's own enum implementing
/// `From<Glyph>` so widgets can render built-in controls (such as stepper minus/plus and panel
/// pin).
pub trait Picture: Copy + Debug + PartialEq + From<Glyph> {
    /// Adds the picture to `pen`, inside the square `r`, in `color`.
    fn draw(self, pen: &mut Shapes, r: FRect, color: Rgb);
}

/// Built-in vector glyphs drawn on a 24-unit [`Grid`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Glyph {
    /// A chevron pointing left: back.
    ChevronLeft,
    /// A chevron pointing right: forward, or folded.
    ChevronRight,
    /// A chevron pointing down: unfolded.
    ChevronDown,
    /// Two chevrons pointing left.
    DoubleChevronLeft,
    /// Two chevrons pointing right.
    DoubleChevronRight,
    /// A chevron up over a chevron down, pointing apart: expand.
    Expand,
    /// A chevron down over a chevron up, pointing together: collapse.
    Collapse,
    /// A cross: close.
    Cross,
    /// A checkmark: selected option.
    Check,
    /// A minus sign.
    Minus,
    /// A plus sign.
    Plus,
    /// A triangle pointing right, filled.
    Play,
    /// Two vertical bars, filled.
    Pause,
    /// A magnifying glass: search.
    Magnifier,
    /// A gear: settings.
    Gear,
    /// An eye: visibility.
    Eye,
    /// A five-pointed star, outlined.
    Star,
    /// A five-pointed star, filled.
    StarFilled,
    /// A pushpin, leaning: pinned.
    Pin,
    /// Three dots in a row: more.
    Dots,
    /// A folder with a tab.
    Folder,
    /// A page with its top right corner folded: file.
    File,
    /// A diagonal pencil: edit/rename.
    Pencil,
    /// A counterclockwise arrow: undo or restart.
    Undo,
    /// A clockwise arrow: redo.
    Redo,
    /// Two chasing arrows: loop.
    Loop,
    /// A loudspeaker sounding.
    Speaker,
    /// A circle struck through: off/muted.
    Prohibited,
    /// Headphones.
    Headphones,
    /// A stopwatch.
    Stopwatch,
    /// A bookmark ribbon.
    Bookmark,
    /// Four squares: grid.
    Grid,
    /// Three bulleted lines: list.
    List,
    /// A lightning bolt, filled.
    Bolt,
}

impl Picture for Glyph {
    fn draw(self, pen: &mut Shapes, r: FRect, color: Rgb) {
        let g = Grid::new(r);
        let p = |x: f32, y: f32| g.p(x, y);
        let w = g.line();
        match self {
            Self::ChevronLeft => pen.stroke(
                &[p(15.0, 5.0), p(8.0, 12.0), p(15.0, 19.0)],
                false,
                w,
                color,
            ),
            Self::Stopwatch => {
                pen.stroke(&g.ring(12.0, 13.0, 7.5), true, w, color);
                pen.stroke(&[p(12.0, 13.0), p(12.0, 9.0)], false, w, color);
                pen.stroke(&[p(9.0, 3.0), p(15.0, 3.0)], false, w, color);
            }
            Self::Eye => {
                let mut eye = g.arc(12.0, 15.64, 10.64, 200.0, 340.0);
                eye.extend(g.arc(12.0, 8.36, 10.64, 20.0, 160.0));
                pen.stroke(&eye, true, w, color);
                pen.stroke(&g.ring(12.0, 12.0, 3.0), true, w, color);
            }
            Self::Gear => {
                pen.stroke(&g.ring(12.0, 12.0, 3.5), true, w, color);
                for i in 0..8 {
                    let a = (i as f32 * 45.0).to_radians();
                    let (c, s) = (a.cos(), a.sin());
                    pen.stroke(
                        &[
                            p(12.0 + 6.5 * c, 12.0 + 6.5 * s),
                            p(12.0 + 10.0 * c, 12.0 + 10.0 * s),
                        ],
                        false,
                        w,
                        color,
                    );
                }
            }
            Self::Undo => {
                pen.stroke(&g.arc(12.0, 12.0, 7.5, 180.0, -135.0), false, w, color);
                pen.stroke(&[p(4.5, 5.0), p(4.5, 10.0), p(9.5, 10.0)], false, w, color);
            }
            Self::Redo => {
                pen.stroke(&g.arc(12.0, 12.0, 7.5, 0.0, 315.0), false, w, color);
                pen.stroke(
                    &[p(19.5, 5.0), p(19.5, 10.0), p(14.5, 10.0)],
                    false,
                    w,
                    color,
                );
            }
            Self::Loop => {
                let mut top = vec![p(4.0, 11.0)];
                top.extend(g.arc(8.0, 9.0, 4.0, 180.0, 270.0));
                top.push(p(20.0, 5.0));
                pen.stroke(&top, false, w, color);
                pen.stroke(&[p(17.0, 2.0), p(20.0, 5.0), p(17.0, 8.0)], false, w, color);
                let mut bottom = vec![p(20.0, 13.0)];
                bottom.extend(g.arc(16.0, 15.0, 4.0, 0.0, 90.0));
                bottom.push(p(4.0, 19.0));
                pen.stroke(&bottom, false, w, color);
                pen.stroke(&[p(7.0, 22.0), p(4.0, 19.0), p(7.0, 16.0)], false, w, color);
            }
            Self::Magnifier => {
                pen.stroke(&g.ring(11.0, 11.0, 7.0), true, w, color);
                pen.stroke(&[p(16.0, 16.0), p(20.5, 20.5)], false, w, color);
            }
            Self::Play => pen.convex(&[p(7.0, 4.0), p(20.0, 12.0), p(7.0, 20.0)], color),
            Self::Pause => {
                pen.convex(
                    &[p(6.0, 5.0), p(10.0, 5.0), p(10.0, 19.0), p(6.0, 19.0)],
                    color,
                );
                pen.convex(
                    &[p(14.0, 5.0), p(18.0, 5.0), p(18.0, 19.0), p(14.0, 19.0)],
                    color,
                );
            }
            Self::Cross => {
                pen.stroke(&[p(6.0, 6.0), p(18.0, 18.0)], false, w, color);
                pen.stroke(&[p(18.0, 6.0), p(6.0, 18.0)], false, w, color);
            }
            Self::Check => {
                pen.stroke(&[p(4.5, 12.5), p(9.5, 17.5), p(19.5, 6.5)], false, w, color);
            }
            Self::Minus => pen.stroke(&[p(6.0, 12.0), p(18.0, 12.0)], false, w, color),
            Self::Plus => {
                pen.stroke(&[p(6.0, 12.0), p(18.0, 12.0)], false, w, color);
                pen.stroke(&[p(12.0, 6.0), p(12.0, 18.0)], false, w, color);
            }
            Self::Star | Self::StarFilled => {
                let points: Vec<FPoint> = (0..10)
                    .map(|i| {
                        let reach = if i % 2 == 0 { 10.0 } else { 4.2 };
                        let a = (-90.0 + i as f32 * 36.0f32).to_radians();
                        p(12.0 + reach * a.cos(), 12.5 + reach * a.sin())
                    })
                    .collect();
                if self == Self::StarFilled {
                    pen.fan(p(12.0, 12.5), &points, color);
                }
                pen.stroke(&points, true, w * 0.8, color);
            }
            Self::Pin => {
                pen.convex(
                    &[p(14.0, 3.0), p(21.0, 10.0), p(17.0, 12.0), p(12.0, 7.0)],
                    color,
                );
                pen.stroke(&[p(9.0, 9.0), p(15.0, 15.0)], false, w * 1.2, color);
                pen.stroke(&[p(11.0, 13.0), p(4.0, 20.0)], false, w, color);
            }
            Self::Speaker => {
                pen.convex(
                    &[p(3.0, 9.0), p(7.0, 9.0), p(7.0, 15.0), p(3.0, 15.0)],
                    color,
                );
                pen.convex(
                    &[p(7.0, 9.0), p(12.0, 4.5), p(12.0, 19.5), p(7.0, 15.0)],
                    color,
                );
                pen.stroke(&g.arc(12.0, 12.0, 4.0, -45.0, 45.0), false, w, color);
                pen.stroke(&g.arc(12.0, 12.0, 8.0, -50.0, 50.0), false, w, color);
            }
            Self::Prohibited => {
                pen.stroke(&g.ring(12.0, 12.0, 8.0), true, w, color);
                pen.stroke(&[p(6.4, 17.6), p(17.6, 6.4)], false, w, color);
            }
            Self::Headphones => {
                pen.stroke(&g.arc(12.0, 13.0, 8.0, 180.0, 360.0), false, w, color);
                pen.convex(
                    &[p(3.0, 13.0), p(7.5, 13.0), p(7.5, 20.0), p(3.0, 20.0)],
                    color,
                );
                pen.convex(
                    &[p(16.5, 13.0), p(21.0, 13.0), p(21.0, 20.0), p(16.5, 20.0)],
                    color,
                );
            }
            Self::DoubleChevronRight => {
                for x in [5.0, 12.0] {
                    pen.stroke(&[p(x, 6.0), p(x + 6.0, 12.0), p(x, 18.0)], false, w, color);
                }
            }
            Self::DoubleChevronLeft => {
                for x in [19.0, 12.0] {
                    pen.stroke(&[p(x, 6.0), p(x - 6.0, 12.0), p(x, 18.0)], false, w, color);
                }
            }
            Self::Expand => {
                pen.stroke(&[p(6.0, 9.0), p(12.0, 3.0), p(18.0, 9.0)], false, w, color);
                pen.stroke(
                    &[p(6.0, 15.0), p(12.0, 21.0), p(18.0, 15.0)],
                    false,
                    w,
                    color,
                );
            }
            Self::Collapse => {
                pen.stroke(&[p(6.0, 3.0), p(12.0, 9.0), p(18.0, 3.0)], false, w, color);
                pen.stroke(
                    &[p(6.0, 21.0), p(12.0, 15.0), p(18.0, 21.0)],
                    false,
                    w,
                    color,
                );
            }
            Self::Dots => {
                for x in [6.0, 12.0, 18.0] {
                    pen.convex(&g.ring(x, 12.0, 2.0), color);
                }
            }
            Self::List => {
                for y in [6.0, 12.0, 18.0] {
                    pen.convex(&g.ring(4.5, y, 1.6), color);
                    pen.stroke(&[p(9.0, y), p(20.0, y)], false, w, color);
                }
            }
            Self::Grid => {
                for (x, y) in [(4.0, 4.0), (13.0, 4.0), (4.0, 13.0), (13.0, 13.0)] {
                    pen.convex(
                        &[p(x, y), p(x + 7.0, y), p(x + 7.0, y + 7.0), p(x, y + 7.0)],
                        color,
                    );
                }
            }
            Self::Bookmark => {
                pen.stroke(
                    &[
                        p(6.0, 3.5),
                        p(18.0, 3.5),
                        p(18.0, 20.5),
                        p(12.0, 15.5),
                        p(6.0, 20.5),
                    ],
                    true,
                    w,
                    color,
                );
            }
            Self::Folder => {
                pen.stroke(
                    &[
                        p(3.0, 19.5),
                        p(3.0, 5.5),
                        p(9.5, 5.5),
                        p(11.5, 8.0),
                        p(21.0, 8.0),
                        p(21.0, 19.5),
                    ],
                    true,
                    w,
                    color,
                );
            }
            Self::File => {
                pen.stroke(
                    &[
                        p(5.5, 3.0),
                        p(13.5, 3.0),
                        p(18.5, 8.0),
                        p(18.5, 21.0),
                        p(5.5, 21.0),
                    ],
                    true,
                    w,
                    color,
                );
                pen.stroke(&[p(13.5, 3.0), p(13.5, 8.0), p(18.5, 8.0)], false, w, color);
            }
            Self::Pencil => {
                pen.stroke(
                    &[
                        p(4.0, 20.0),
                        p(5.5, 14.5),
                        p(15.5, 4.5),
                        p(19.5, 8.5),
                        p(9.5, 18.5),
                    ],
                    true,
                    w,
                    color,
                );
            }
            Self::ChevronRight => {
                pen.stroke(&[p(9.0, 6.0), p(15.0, 12.0), p(9.0, 18.0)], false, w, color);
            }
            Self::ChevronDown => {
                pen.stroke(&[p(6.0, 9.0), p(12.0, 15.0), p(18.0, 9.0)], false, w, color);
            }
            Self::Bolt => {
                pen.convex(
                    &[p(14.0, 2.0), p(5.0, 14.0), p(11.0, 14.0), p(13.0, 10.0)],
                    color,
                );
                pen.convex(
                    &[p(13.0, 10.0), p(11.0, 14.0), p(10.0, 22.0), p(19.0, 10.0)],
                    color,
                );
            }
        }
    }
}

/// A 24-unit grid laid over a square for vector glyph drawing.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Grid {
    r: FRect,
    u: f32,
}

impl Grid {
    /// Creates a grid over the square `r`.
    #[must_use]
    pub fn new(r: FRect) -> Self {
        Self { r, u: r.w / 24.0 }
    }

    /// Converts grid coordinates `(x, y)` to pixels.
    #[must_use]
    pub fn p(&self, x: f32, y: f32) -> FPoint {
        FPoint::new(self.r.x + x * self.u, self.r.y + y * self.u)
    }

    /// Default stroke width in pixels (2 grid units).
    #[must_use]
    pub fn line(&self) -> f32 {
        2.0 * self.u
    }

    /// Points along a circular arc around `(cx, cy)` with `radius` grid units, from `from` to `to`
    /// degrees clockwise on screen.
    #[must_use]
    pub fn arc(&self, cx: f32, cy: f32, radius: f32, from: f32, to: f32) -> Vec<FPoint> {
        let steps = 24;
        (0..=steps)
            .map(|i| {
                let a = (from + (to - from) * i as f32 / steps as f32).to_radians();
                self.p(cx + radius * a.cos(), cy + radius * a.sin())
            })
            .collect()
    }

    /// Points around a full circle centered at `(cx, cy)` with `radius` grid units.
    #[must_use]
    pub fn ring(&self, cx: f32, cy: f32, radius: f32) -> Vec<FPoint> {
        self.arc(cx, cy, radius, 0.0, 360.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_grid_spans_its_square() {
        let g = Grid::new(FRect::new(10.0, 20.0, 48.0, 48.0));
        let corner = g.p(24.0, 24.0);
        assert!((corner.x - 58.0).abs() < 0.01 && (corner.y - 68.0).abs() < 0.01);
        assert!((g.line() - 4.0).abs() < 0.01);
        let ring = g.ring(12.0, 12.0, 12.0);
        assert!((ring[0].x - 58.0).abs() < 0.01, "{:?}", ring[0]);
    }

    #[test]
    fn every_glyph_draws_something() {
        let r = FRect::new(0.0, 0.0, 24.0, 24.0);
        for glyph in [
            Glyph::ChevronLeft,
            Glyph::Check,
            Glyph::Star,
            Glyph::StarFilled,
            Glyph::Bolt,
            Glyph::Grid,
            Glyph::Speaker,
        ] {
            let mut pen = Shapes::default();
            glyph.draw(&mut pen, r, (255, 255, 255));
            assert!(!pen.is_empty(), "{glyph:?}");
        }
    }
}
