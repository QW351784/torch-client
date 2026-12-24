//! Horizon's enchantment glint colour (`pvp::Tweaks::glint_texel`, LGPL-3.0-or-later).
//!
//! Off keeps vanilla's purple glint. On tints each glint sample's brightest channel by
//! a solid colour, so the pattern, speed and strength stay vanilla's. Resource packs and
//! OptiFine CIT glints keep their own colours.

use super::crosshair::CrosshairColour;

/// RGBA float uniform for the glint shaders: alpha 1 when a custom colour is active,
/// 0 for vanilla's texture colours (`unpack4x8unorm`'s layout).
pub fn glint_tint(colour: Option<CrosshairColour>) -> [f32; 4] {
    let Some(colour) = colour.filter(|c| c.is_solid()) else {
        return [0.0; 4];
    };
    let argb = colour.argb();
    [
        ((argb >> 16) & 0xFF) as f32 / 255.0,
        ((argb >> 8) & 0xFF) as f32 / 255.0,
        (argb & 0xFF) as f32 / 255.0,
        1.0,
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn glint_colour_is_off_by_default() {
        assert_eq!(glint_tint(None), [0.0; 4]);
        assert_eq!(glint_tint(Some(CrosshairColour::Inverted)), [0.0; 4]);
    }

    #[test]
    fn custom_glint_colour_packs_rgb_with_active_alpha() {
        assert_eq!(
            glint_tint(Some(CrosshairColour::Red)),
            [1.0, 0.0, 0.0, 1.0]
        );
        assert_eq!(
            glint_tint(Some(CrosshairColour::Green)),
            [64.0 / 255.0, 1.0, 64.0 / 255.0, 1.0]
        );
    }
}
