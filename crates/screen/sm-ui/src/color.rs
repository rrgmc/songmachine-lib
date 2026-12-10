//! Colors and arithmetic on them: tinting, shading, mixing, HSV conversion, and WCAG contrast.

/// An RGB color.
pub type Rgb = (u8, u8, u8);

/// Converts HSV (`hue` in `0.0..360.0`, `sat` and `val` in `0.0..=1.0`) to [`Rgb`].
#[must_use]
pub fn hsv_to_rgb(hue: f32, sat: f32, val: f32) -> Rgb {
    let h = hue.rem_euclid(360.0);
    let s = sat.clamp(0.0, 1.0);
    let v = val.clamp(0.0, 1.0);
    let c = v * s;
    let x = c * (1.0 - ((h / 60.0) % 2.0 - 1.0).abs());
    let m = v - c;
    let (r, g, b) = match (h / 60.0) as u8 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    (
        ((r + m) * 255.0).round().clamp(0.0, 255.0) as u8,
        ((g + m) * 255.0).round().clamp(0.0, 255.0) as u8,
        ((b + m) * 255.0).round().clamp(0.0, 255.0) as u8,
    )
}

/// Converts [`Rgb`] to `(hue, sat, val)` with `hue` in `0.0..360.0` and `sat`, `val` in `0.0..=1.0`.
#[must_use]
pub fn rgb_to_hsv((r, g, b): Rgb) -> (f32, f32, f32) {
    let (r, g, b) = (
        f32::from(r) / 255.0,
        f32::from(g) / 255.0,
        f32::from(b) / 255.0,
    );
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let delta = max - min;
    let hue = if delta == 0.0 {
        0.0
    } else if (max - r).abs() < f32::EPSILON {
        60.0 * (((g - b) / delta).rem_euclid(6.0))
    } else if (max - g).abs() < f32::EPSILON {
        60.0 * (((b - r) / delta) + 2.0)
    } else {
        60.0 * (((r - g) / delta) + 4.0)
    };
    let sat = if max == 0.0 { 0.0 } else { delta / max };
    (hue, sat, max)
}

/// Moves `color` toward white by `amount` (`0.0` keeps it, `1.0` is white).
#[must_use]
pub fn tint((r, g, b): Rgb, amount: f32) -> Rgb {
    let lift = |c: u8| (f32::from(c) + (255.0 - f32::from(c)) * amount).clamp(0.0, 255.0) as u8;
    (lift(r), lift(g), lift(b))
}

/// Scales `color` toward black by `factor` (`1.0` keeps it).
#[must_use]
pub fn shade((r, g, b): Rgb, factor: f32) -> Rgb {
    let scale = |c: u8| (f32::from(c) * factor).clamp(0.0, 255.0) as u8;
    (scale(r), scale(g), scale(b))
}

/// A readable text color on `fill`: a dark shade of `fill` on a light fill, light gray on a dark
/// one.
#[must_use]
pub fn text_on(fill: Rgb) -> Rgb {
    let (r, g, b) = fill;
    let luma = 0.299 * f32::from(r) + 0.587 * f32::from(g) + 0.114 * f32::from(b);
    if luma > 110.0 {
        shade(fill, 0.3)
    } else {
        (225, 225, 230)
    }
}

/// Linearly interpolates `from` toward `to` by `t` (`0.0` is `from`, `1.0` is `to`).
#[must_use]
pub fn mix(from: Rgb, to: Rgb, t: f32) -> Rgb {
    let one = |a: u8, b: u8| (f32::from(a) + (f32::from(b) - f32::from(a)) * t).round() as u8;
    (one(from.0, to.0), one(from.1, to.1), one(from.2, to.2))
}

/// Relative luminance of `color` (`0.0` black to `1.0` white), per WCAG.
#[must_use]
pub fn luminance((r, g, b): Rgb) -> f32 {
    let channel = |c: u8| {
        let c = f32::from(c) / 255.0;
        if c <= 0.03928 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * channel(r) + 0.7152 * channel(g) + 0.0722 * channel(b)
}

/// WCAG contrast ratio between two colors (`1.0` identical to `21.0` black on white).
#[must_use]
pub fn contrast(a: Rgb, b: Rgb) -> f32 {
    let (x, y) = (luminance(a), luminance(b));
    let (high, low) = if x > y { (x, y) } else { (y, x) };
    (high + 0.05) / (low + 0.05)
}

/// Minimum WCAG contrast ratio for ordinary text, used by [`behind_text`].
pub const BEHIND_TEXT_CONTRAST: f32 = 4.5;

/// Darkens `color` toward `background` until text in `ink` reaches [`BEHIND_TEXT_CONTRAST`].
#[must_use]
pub fn behind_text(color: Rgb, background: Rgb, ink: Rgb) -> Rgb {
    const STEPS: u8 = 20;
    (0..=STEPS)
        .map(|step| mix(color, background, f32::from(step) / f32::from(STEPS)))
        .find(|shade| contrast(*shade, ink) >= BEHIND_TEXT_CONTRAST)
        .unwrap_or(background)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hsv_and_rgb_round_trip() {
        for rgb in [
            (0, 0, 0),
            (255, 255, 255),
            (128, 128, 128),
            (255, 0, 0),
            (0, 255, 0),
            (0, 0, 255),
            (255, 255, 0),
            (0, 255, 255),
            (255, 0, 255),
        ] {
            let (h, s, v) = rgb_to_hsv(rgb);
            assert_eq!(hsv_to_rgb(h, s, v), rgb, "round trip for {rgb:?}");
        }
    }

    #[test]
    fn contrast_runs_from_one_to_twenty_one() {
        assert!((contrast((0, 0, 0), (255, 255, 255)) - 21.0).abs() < 0.01);
        assert!((contrast((90, 90, 90), (90, 90, 90)) - 1.0).abs() < 0.01);
    }

    #[test]
    fn text_is_dark_on_light_fills_and_light_on_dark_ones() {
        assert!(text_on((20, 20, 24)).0 > 200, "light on black");
        assert!(text_on((235, 235, 230)).0 < 100, "dark on white");
    }
}
