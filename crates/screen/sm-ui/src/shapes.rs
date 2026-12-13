//! Triangles gathered and drawn in one `render_geometry` call: rounded rectangles, outlines,
//! strokes, discs, and gradients.

use std::f32::consts::TAU;

use sdl3::pixels::FColor;
use sdl3::render::{Canvas, FPoint, FRect, RenderTarget, Vertex, VertexIndices};

use crate::color::Rgb;

/// Triangles to draw in one call, in pixels. Its buffer is recycled via [`kept_vertices`] on drop.
#[derive(Debug)]
pub struct Shapes {
    vertices: Vec<Vertex>,
}

impl Default for Shapes {
    fn default() -> Self {
        Self {
            vertices: kept_vertices(),
        }
    }
}

impl Drop for Shapes {
    fn drop(&mut self) {
        keep_vertices(std::mem::take(&mut self.vertices));
    }
}

thread_local! {
    static VERTICES: std::cell::Cell<Vec<Vertex>> = const { std::cell::Cell::new(Vec::new()) };
}

/// Takes the recycled triangle buffer (cleared), or a fresh one while another drawing holds it.
#[must_use]
pub fn kept_vertices() -> Vec<Vertex> {
    let mut vertices = VERTICES.take();
    vertices.clear();
    vertices
}

/// Returns `vertices` to the thread-local pool unless a larger buffer is already kept.
pub fn keep_vertices(vertices: Vec<Vertex>) {
    let kept = VERTICES.take();
    VERTICES.set(if kept.capacity() > vertices.capacity() {
        kept
    } else {
        vertices
    });
}

/// Converts `color` to an opaque SDL floating-point color.
pub(crate) fn fcolor((r, g, b): Rgb) -> FColor {
    FColor {
        r: f32::from(r) / 255.0,
        g: f32::from(g) / 255.0,
        b: f32::from(b) / 255.0,
        a: 1.0,
    }
}

impl Shapes {
    /// Whether nothing has been added since the last draw.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.vertices.is_empty()
    }

    /// Draws all queued triangles in one `render_geometry` call and clears the buffer.
    pub fn draw<T: RenderTarget>(&mut self, canvas: &mut Canvas<T>) -> Result<(), sdl3::Error> {
        if self.vertices.is_empty() {
            return Ok(());
        }
        let drawn = canvas.render_geometry(&self.vertices, None, VertexIndices::Sequential);
        self.vertices.clear();
        drawn
    }

    fn triangle(&mut self, points: [FPoint; 3], color: FColor) {
        for position in points {
            self.vertices.push(Vertex {
                position,
                color,
                tex_coord: FPoint::new(0.0, 0.0),
            });
        }
    }

    /// Filled rectangle as two triangles.
    pub fn rect(&mut self, r: FRect, color: Rgb) {
        let color = fcolor(color);
        let corners = [
            FPoint::new(r.x, r.y),
            FPoint::new(r.x + r.w, r.y),
            FPoint::new(r.x + r.w, r.y + r.h),
            FPoint::new(r.x, r.y + r.h),
        ];
        self.triangle([corners[0], corners[1], corners[2]], color);
        self.triangle([corners[0], corners[2], corners[3]], color);
    }

    /// A one-pixel outline just inside `r`.
    pub fn outline(&mut self, r: FRect, color: Rgb) {
        if r.w <= 2.0 || r.h <= 2.0 {
            return self.rect(r, color);
        }
        self.rect(FRect::new(r.x, r.y, r.w, 1.0), color);
        self.rect(FRect::new(r.x, r.y + r.h - 1.0, r.w, 1.0), color);
        self.rect(FRect::new(r.x, r.y + 1.0, 1.0, r.h - 2.0), color);
        self.rect(
            FRect::new(r.x + r.w - 1.0, r.y + 1.0, 1.0, r.h - 2.0),
            color,
        );
    }

    /// `r` filled with `fill` inside a border `lines` pixels wide in `edge`, as two rectangles.
    pub fn framed(&mut self, r: FRect, fill: Rgb, edge: Rgb, lines: f32) {
        self.rect(r, edge);
        let inner = FRect::new(
            r.x + lines,
            r.y + lines,
            r.w - 2.0 * lines,
            r.h - 2.0 * lines,
        );
        if inner.w > 0.0 && inner.h > 0.0 {
            self.rect(inner, fill);
        }
    }

    /// A quad with per-corner colors `[top_left, top_right, bottom_right, bottom_left]`.
    pub(crate) fn quad_gradient(&mut self, points: [FPoint; 4], colors: [FColor; 4]) {
        for i in [0, 1, 2, 0, 2, 3] {
            self.vertices.push(Vertex {
                position: points[i],
                color: colors[i],
                tex_coord: FPoint::new(0.0, 0.0),
            });
        }
    }

    /// A filled convex polygon.
    pub fn convex(&mut self, points: &[FPoint], color: Rgb) {
        let color = fcolor(color);
        for pair in points.windows(2).skip(1) {
            self.triangle([points[0], pair[0], pair[1]], color);
        }
    }

    /// A polygon filled as a triangle fan from `center` (supports star-shaped non-convex polygons).
    pub fn fan(&mut self, center: FPoint, points: &[FPoint], color: Rgb) {
        let color = fcolor(color);
        for i in 0..points.len() {
            self.triangle([center, points[i], points[(i + 1) % points.len()]], color);
        }
    }

    fn rounded_points(r: FRect, radius: f32) -> [FPoint; 28] {
        let radius = radius.min(r.w / 2.0).min(r.h / 2.0).max(0.0);
        let steps = 6;
        let corners = [
            (r.x + r.w - radius, r.y + r.h - radius, 0.0),
            (r.x + radius, r.y + r.h - radius, 0.25),
            (r.x + radius, r.y + radius, 0.5),
            (r.x + r.w - radius, r.y + radius, 0.75),
        ];
        std::array::from_fn(|n| {
            let (cx, cy, start) = corners[n / (steps + 1)];
            let i = n % (steps + 1);
            let a = (start + 0.25 * i as f32 / steps as f32) * TAU;
            FPoint::new(cx + radius * a.cos(), cy + radius * a.sin())
        })
    }

    /// Filled rounded rectangle with corner `radius`.
    pub fn rounded(&mut self, r: FRect, radius: f32, color: Rgb) {
        if r.w <= 0.0 || r.h <= 0.0 {
            return;
        }
        let points = Self::rounded_points(r, radius);
        self.convex(&points, color);
    }

    /// Rounded rectangle outline `width` thick, just inside `r`.
    pub fn rounded_outline(&mut self, r: FRect, radius: f32, width: f32, color: Rgb) {
        let half = width / 2.0;
        let inner = FRect::new(r.x + half, r.y + half, r.w - width, r.h - width);
        if inner.w <= 0.0 || inner.h <= 0.0 {
            return;
        }
        let points = Self::rounded_points(inner, (radius - half).max(0.0));
        self.stroke(&points, true, width, color);
    }

    /// Polyline through `points`, `width` thick; closed back to the first point when `closed`.
    pub fn stroke(&mut self, points: &[FPoint], closed: bool, width: f32, color: Rgb) {
        let color = fcolor(color);
        let half = width / 2.0;
        let n = points.len();
        let segments = if closed { n } else { n.saturating_sub(1) };
        for i in 0..segments {
            let (a, b) = (points[i], points[(i + 1) % n]);
            let (dx, dy) = (b.x - a.x, b.y - a.y);
            let len = dx.hypot(dy);
            if len == 0.0 {
                continue;
            }
            let (nx, ny) = (-dy / len * half, dx / len * half);
            let (ex, ey) = (dx / len * half, dy / len * half);
            let a = FPoint::new(a.x - ex, a.y - ey);
            let b = FPoint::new(b.x + ex, b.y + ey);
            let corners = [
                FPoint::new(a.x + nx, a.y + ny),
                FPoint::new(b.x + nx, b.y + ny),
                FPoint::new(b.x - nx, b.y - ny),
                FPoint::new(a.x - nx, a.y - ny),
            ];
            self.triangle([corners[0], corners[1], corners[2]], color);
            self.triangle([corners[0], corners[2], corners[3]], color);
        }
    }

    /// Filled disc centered at `(x, y)` with radius `r`.
    pub fn circle(&mut self, (x, y): (f32, f32), r: f32, color: Rgb) {
        let points: [FPoint; 32] = std::array::from_fn(|i| {
            let a = i as f32 / 32.0 * TAU;
            FPoint::new(x + r * a.cos(), y + r * a.sin())
        });
        self.convex(&points, color);
    }
}
