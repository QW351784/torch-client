//! Horizon's custom hit colour (`pvp::Hit`, LGPL-3.0-or-later).
//!
//! Off keeps vanilla's hurt overlay: `OverlayTexture`'s red over 30%. On picks a solid
//! colour and how much of it covers hurt mobs and players (0-100%). Shader packs keep
//! vanilla's red.

use super::crosshair::CrosshairColour;

pub const HIT_OPACITY_DEFAULT: u32 = 30;
pub const HIT_OPACITY_MIN: u32 = 0;
pub const HIT_OPACITY_MAX: u32 = 100;
/// Vanilla's hurt overlay alpha (remaining entity colour); the overlay strength is 30.2%.
pub const VANILLA_HIT_OVERLAY_ALPHA: f32 = 0.698;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HitColourSettings {
    pub custom: bool,
    pub colour: CrosshairColour,
    /// How much of the colour covers the hurt entity, in percent.
    pub opacity: u32,
}

impl Default for HitColourSettings {
    fn default() -> Self {
        Self {
            custom: false,
            colour: CrosshairColour::Red,
            opacity: HIT_OPACITY_DEFAULT,
        }
    }
}

impl HitColourSettings {
    /// What of the entity's own colour stays after the hurt overlay (1 = no overlay).
    pub fn overlay_alpha(self) -> f32 {
        if !self.custom {
            return VANILLA_HIT_OVERLAY_ALPHA;
        }
        let percent = self.opacity.clamp(HIT_OPACITY_MIN, HIT_OPACITY_MAX);
        let alpha = (percent * 255 + 50) / 100;
        1.0 - alpha as f32 / 255.0
    }

    /// The overlay colour in sRGB, matching the entity shader's mix.
    pub fn rgb(self) -> [f32; 3] {
        let colour = if self.colour.is_solid() {
            self.colour
        } else {
            CrosshairColour::Red
        };
        let argb = colour.argb();
        [
            ((argb >> 16) & 0xFF) as f32 / 255.0,
            ((argb >> 8) & 0xFF) as f32 / 255.0,
            (argb & 0xFF) as f32 / 255.0,
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hit_colour_defaults_to_vanilla_red() {
        let hit = HitColourSettings::default();
        assert!(!hit.custom);
        assert_eq!(hit.colour, CrosshairColour::Red);
        assert_eq!(hit.rgb(), [1.0, 0.0, 0.0]);
        assert!((hit.overlay_alpha() - VANILLA_HIT_OVERLAY_ALPHA).abs() < 1e-6);
    }

    #[test]
    fn custom_hit_colour_sets_rgb_and_overlay_alpha() {
        let hit = HitColourSettings {
            custom: true,
            colour: CrosshairColour::Green,
            opacity: 40,
        };
        // 40% of 255 rounded is 102, leaving 153/255 for the entity's own colour.
        assert!((hit.overlay_alpha() - 0.6).abs() < 1e-3, "{}", hit.overlay_alpha());
        assert_eq!(hit.rgb(), [64.0 / 255.0, 1.0, 64.0 / 255.0]);
        let full = HitColourSettings { opacity: 100, ..hit };
        assert_eq!(full.overlay_alpha(), 0.0);
        let none = HitColourSettings { opacity: 0, ..hit };
        assert_eq!(none.overlay_alpha(), 1.0);
        let clamped = HitColourSettings { opacity: 999, ..hit };
        assert_eq!(clamped.overlay_alpha(), 0.0);
    }
}
