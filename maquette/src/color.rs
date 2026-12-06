//! Window-free sRGB color type for the headless Maquette core.
//!
//! Replaces `bevy::prelude::Color` inside the headless library so
//! `maquette-cli` (built with `--no-default-features`) has zero
//! transitive dependency on `bevy`. When the `gui` feature is enabled,
//! lossless `From` conversions bridge cleanly between this type and
//! `bevy::prelude::Color`.

/// Non-premultiplied sRGBA components in `0.0..=1.0`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Srgba {
    pub red: f32,
    pub green: f32,
    pub blue: f32,
    pub alpha: f32,
}

/// Linear-light RGBA components (IEC 61966-2-1 sRGB transfer decoded).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LinearRgba {
    pub red: f32,
    pub green: f32,
    pub blue: f32,
    pub alpha: f32,
}

/// Compact sRGBA color used throughout Maquette's headless core.
///
/// Mirrors the small subset of `bevy::prelude::Color` that the core
/// actually needs (`srgb`, `srgba`, `WHITE`, `BLACK`, `to_srgba`,
/// `to_linear`) so call sites stay idiomatic and readable.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Color {
    r: f32,
    g: f32,
    b: f32,
    a: f32,
}

impl Color {
    pub const WHITE: Self = Self::srgb(1.0, 1.0, 1.0);
    pub const BLACK: Self = Self::srgb(0.0, 0.0, 0.0);

    /// Construct an opaque sRGB color (`alpha = 1.0`).
    #[inline]
    pub const fn srgb(r: f32, g: f32, b: f32) -> Self {
        Self { r, g, b, a: 1.0 }
    }

    /// Construct an sRGBA color.
    #[inline]
    pub const fn srgba(r: f32, g: f32, b: f32, a: f32) -> Self {
        Self { r, g, b, a }
    }

    /// Return sRGBA components.
    #[inline]
    pub const fn to_srgba(self) -> Srgba {
        Srgba {
            red: self.r,
            green: self.g,
            blue: self.b,
            alpha: self.a,
        }
    }

    /// Convert to linear-light RGBA using the standard IEC 61966-2-1
    /// sRGB electro-optical transfer function (matches `bevy_color`).
    #[inline]
    pub fn to_linear(self) -> LinearRgba {
        LinearRgba {
            red: srgb_to_linear(self.r),
            green: srgb_to_linear(self.g),
            blue: srgb_to_linear(self.b),
            alpha: self.a,
        }
    }

    /// Convert into `bevy::prelude::Color` (GUI builds only).
    #[cfg(feature = "gui")]
    #[inline]
    pub fn to_bevy(self) -> bevy::prelude::Color {
        bevy::prelude::Color::srgba(self.r, self.g, self.b, self.a)
    }

    /// Convert from `bevy::prelude::Color` (GUI builds only).
    #[cfg(feature = "gui")]
    #[inline]
    pub fn from_bevy(c: bevy::prelude::Color) -> Self {
        let s = c.to_srgba();
        Self::srgba(s.red, s.green, s.blue, s.alpha)
    }
}

impl Default for Color {
    fn default() -> Self {
        Self::WHITE
    }
}

/// IEC 61966-2-1 sRGB → linear-light channel conversion.
#[inline]
fn srgb_to_linear(c: f32) -> f32 {
    let sign = c.signum();
    let abs = c.abs();
    let lin = if abs <= 0.04045 {
        abs / 12.92
    } else {
        ((abs + 0.055) / 1.055).powf(2.4)
    };
    sign * lin
}

#[cfg(feature = "gui")]
impl From<Color> for bevy::prelude::Color {
    #[inline]
    fn from(c: Color) -> Self {
        c.to_bevy()
    }
}

#[cfg(feature = "gui")]
impl From<bevy::prelude::Color> for Color {
    #[inline]
    fn from(c: bevy::prelude::Color) -> Self {
        Self::from_bevy(c)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn constants_have_expected_channels() {
        let w = Color::WHITE.to_srgba();
        assert_eq!((w.red, w.green, w.blue, w.alpha), (1.0, 1.0, 1.0, 1.0));
        let b = Color::BLACK.to_srgba();
        assert_eq!((b.red, b.green, b.blue, b.alpha), (0.0, 0.0, 0.0, 1.0));
    }

    #[test]
    fn srgb_to_linear_endpoints_and_midpoint() {
        let black = Color::BLACK.to_linear();
        assert_eq!(black.red, 0.0);
        let white = Color::WHITE.to_linear();
        assert!((white.red - 1.0).abs() < 1e-6);

        // IEC 61966-2-1: sRGB 0.5 ≈ linear 0.21404114.
        let mid = Color::srgb(0.5, 0.02, 0.75).to_linear();
        assert!((mid.red - 0.21404114).abs() < 1e-5);
        assert!((mid.green - (0.02 / 12.92)).abs() < 1e-6);
        assert!((mid.blue - 0.52252155).abs() < 1e-5);
        assert_eq!(mid.alpha, 1.0);
    }

    #[cfg(feature = "gui")]
    #[test]
    fn bevy_round_trip_matches_linear_conversion() {
        let c = Color::srgba(0.35, 0.70, 0.90, 0.85);
        let bc: bevy::prelude::Color = c.into();
        let back: Color = bc.into();
        assert_eq!(c, back);
        let lin_ours = c.to_linear();
        let lin_bevy = bc.to_linear();
        assert!((lin_ours.red - lin_bevy.red).abs() < 1e-5);
        assert!((lin_ours.green - lin_bevy.green).abs() < 1e-5);
        assert!((lin_ours.blue - lin_bevy.blue).abs() < 1e-5);
        assert!((lin_ours.alpha - lin_bevy.alpha).abs() < 1e-5);
    }
}
