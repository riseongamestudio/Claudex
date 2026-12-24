//! Palette tokens read from the UI source, so pixel checks follow the design
//! instead of repeating its colours.
#![allow(dead_code)]

const SOURCE: &str = include_str!("../../ui/theme.slint");

/// An opaque `Theme` colour, e.g. `token("elevated")`. The offscreen platform
/// reports no system preference, so this is the dark one.
pub fn token(name: &str) -> (u8, u8, u8) {
    let key = format!("<color> {name}: ");
    let at = SOURCE
        .find(&key)
        .unwrap_or_else(|| panic!("Theme.{name} missing"));
    let value = SOURCE[at + key.len()..].split(';').next().unwrap();
    let dark = value.rsplit(':').next().unwrap().trim();
    let Some(hex) = dark.strip_prefix('#') else {
        return token(dark);
    };
    assert_eq!(hex.len(), 6, "Theme.{name} is not opaque");
    let part = |i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap();
    (part(0), part(2), part(4))
}

/// Whether a pixel shows `name`. A layer drawn through `opacity` may come out
/// one step off after rounding.
pub fn near(pixel: slint::Rgb8Pixel, name: &str) -> bool {
    let (r, g, b) = token(name);
    pixel.r.abs_diff(r) <= 1 && pixel.g.abs_diff(g) <= 1 && pixel.b.abs_diff(b) <= 1
}
