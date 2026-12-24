//! Horizon's custom block outline settings (`pvp::Outline`, LGPL-3.0-or-later).
//!
//! Off means vanilla's black 40% stroke at one line width. On gives a solid colour at
//! 10-100% opacity, 1-4 times vanilla's stroke width (framebuffer pixels,
//! `Window.getAppropriateLineWidth` = `max(2.5, width / 1920 * 2.5)`), and an optional
//! fill colour at 25% over every face of the targeted block's shape.

use super::crosshair::CrosshairColour;

pub const OUTLINE_OPACITY_DEFAULT: u32 = 40;
pub const OUTLINE_OPACITY_MIN: u32 = 10;
pub const OUTLINE_OPACITY_MAX: u32 = 100;
pub const OUTLINE_THICKNESS_DEFAULT: u32 = 1;
pub const OUTLINE_THICKNESS_MIN: u32 = 1;
pub const OUTLINE_THICKNESS_MAX: u32 = 4;
/// How much of the fill colour covers the block's faces, in percent.
pub const OUTLINE_FILL_OPACITY: u32 = 25;

/// `Window.getAppropriateLineWidth`, in framebuffer pixels.
pub fn outline_width(framebuffer_width: u32) -> f32 {
    2.5_f32.max(framebuffer_width as f32 / 1920.0 * 2.5)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BlockOutlineSettings {
    pub custom: bool,
    pub colour: CrosshairColour,
    /// 10-100 percent.
    pub opacity: u32,
    /// 1-4 times vanilla's stroke width.
    pub thickness: u32,
    /// Optional face tint, always at `OUTLINE_FILL_OPACITY` percent.
    pub fill: Option<CrosshairColour>,
}

impl Default for BlockOutlineSettings {
    fn default() -> Self {
        Self {
            custom: false,
            colour: CrosshairColour::Black,
            opacity: OUTLINE_OPACITY_DEFAULT,
            thickness: OUTLINE_THICKNESS_DEFAULT,
            fill: None,
        }
    }
}

impl BlockOutlineSettings {
    /// The stroke's ARGB and its thickness multiplier; `None` for vanilla's stroke.
    pub fn stroke(self) -> Option<(u32, f32)> {
        self.custom.then(|| {
            (
                with_opacity(
                    self.colour,
                    self.opacity.clamp(OUTLINE_OPACITY_MIN, OUTLINE_OPACITY_MAX),
                ),
                self.thickness
                    .clamp(OUTLINE_THICKNESS_MIN, OUTLINE_THICKNESS_MAX) as f32,
            )
        })
    }

    /// The fill's ARGB, only while the custom outline is on.
    pub fn fill_argb(self) -> Option<u32> {
        self.custom
            .then_some(self.fill)
            .flatten()
            .filter(|colour| colour.is_solid())
            .map(|colour| with_opacity(colour, OUTLINE_FILL_OPACITY))
    }

    /// Stroke width in framebuffer pixels (`outline_width` times the thickness setting).
    pub fn stroke_pixels(self, framebuffer_width: u32) -> f32 {
        let thickness = self
            .thickness
            .clamp(OUTLINE_THICKNESS_MIN, OUTLINE_THICKNESS_MAX) as f32;
        outline_width(framebuffer_width) * thickness
    }
}

/// Percent of 255, rounded (Horizon's `alpha`).
pub fn opacity_alpha(percent: u32) -> u32 {
    (percent.min(100) * 255 + 50) / 100
}

pub fn with_opacity(colour: CrosshairColour, percent: u32) -> u32 {
    (colour.argb() & 0x00FF_FFFF) | opacity_alpha(percent) << 24
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_outline_is_vanillas_black_forty_percent() {
        let outline = BlockOutlineSettings::default();
        assert_eq!(outline.stroke(), None);
        assert_eq!(outline.fill_argb(), None);
        let enabled = BlockOutlineSettings {
            custom: true,
            ..outline
        };
        assert_eq!(enabled.stroke(), Some((0x6600_0000, 1.0)));
        assert_eq!(with_opacity(CrosshairColour::Red, 100), 0xFFFF_0000);
        assert_eq!(with_opacity(CrosshairColour::White, 25), 0x40FF_FFFF);
    }

    #[test]
    fn fill_only_while_custom_and_thickness_scales_line_width() {
        let mut outline = BlockOutlineSettings {
            custom: true,
            colour: CrosshairColour::Cyan,
            opacity: 70,
            thickness: 3,
            fill: Some(CrosshairColour::Blue),
        };
        let (argb, thickness) = outline.stroke().unwrap();
        assert_eq!(argb & 0x00FF_FFFF, 0x0040_FFFF);
        assert_eq!(argb >> 24, opacity_alpha(70));
        assert_eq!(thickness, 3.0);
        assert_eq!(outline.fill_argb(), Some(0x4040_80FF));
        assert_eq!(outline_width(1920), 2.5);
        assert_eq!(outline_width(3840), 5.0);
        assert_eq!(outline_width(2560), 2560.0 / 1920.0 * 2.5);
        assert_eq!(outline.stroke_pixels(1920), 7.5);
        outline.custom = false;
        assert_eq!(outline.stroke(), None);
        assert_eq!(outline.fill_argb(), None);
        outline.custom = true;
        outline.thickness = 99;
        outline.opacity = 1;
        assert_eq!(outline.stroke().unwrap().1, 4.0);
        assert_eq!(outline.stroke().unwrap().0 >> 24, opacity_alpha(10));
    }
}