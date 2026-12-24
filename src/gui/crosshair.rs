//! Custom crosshair ported from Horizon's PvP & HUD (`pvp::Crosshair`, `pvp::Mask`,
//! `game/entities/pvp.rs::draw_custom_crosshair`). Horizon is LGPL-3.0-or-later.
//!
//! The mask is a 64x64 pixel grid centred on the middle pixel of vanilla's 15x15
//! crosshair sprite. Each frame draws the cached-on-stack runs as one-pixel-tall quads.

use super::painter::Painter;

pub const CROSSHAIR_SIZE_DEFAULT: u32 = 7;
pub const CROSSHAIR_SIZE_MIN: u32 = 1;
pub const CROSSHAIR_SIZE_MAX: u32 = 12;
pub const CROSSHAIR_GAP_DEFAULT: u32 = 0;
pub const CROSSHAIR_GAP_MIN: u32 = 0;
pub const CROSSHAIR_GAP_MAX: u32 = 8;
pub const CROSSHAIR_THICKNESS_DEFAULT: u32 = 1;
pub const CROSSHAIR_THICKNESS_MIN: u32 = 1;
pub const CROSSHAIR_THICKNESS_MAX: u32 = 4;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CrosshairShape {
    #[default]
    Cross,
    T,
    X,
    Circle,
    Square,
    Dot,
}

impl CrosshairShape {
    pub fn name(self) -> &'static str {
        match self {
            CrosshairShape::Cross => "cross",
            CrosshairShape::T => "t",
            CrosshairShape::X => "x",
            CrosshairShape::Circle => "circle",
            CrosshairShape::Square => "square",
            CrosshairShape::Dot => "dot",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        [
            CrosshairShape::Cross,
            CrosshairShape::T,
            CrosshairShape::X,
            CrosshairShape::Circle,
            CrosshairShape::Square,
            CrosshairShape::Dot,
        ]
        .into_iter()
        .find(|shape| shape.name() == name)
    }

    pub fn next(self) -> Self {
        match self {
            CrosshairShape::Cross => CrosshairShape::T,
            CrosshairShape::T => CrosshairShape::X,
            CrosshairShape::X => CrosshairShape::Circle,
            CrosshairShape::Circle => CrosshairShape::Square,
            CrosshairShape::Square => CrosshairShape::Dot,
            CrosshairShape::Dot => CrosshairShape::Cross,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CrosshairColour {
    #[default]
    Inverted,
    White,
    Red,
    Orange,
    Yellow,
    Green,
    Cyan,
    Blue,
    Magenta,
    Black,
}

impl CrosshairColour {
    pub fn name(self) -> &'static str {
        match self {
            CrosshairColour::Inverted => "inverted",
            CrosshairColour::White => "white",
            CrosshairColour::Red => "red",
            CrosshairColour::Orange => "orange",
            CrosshairColour::Yellow => "yellow",
            CrosshairColour::Green => "green",
            CrosshairColour::Cyan => "cyan",
            CrosshairColour::Blue => "blue",
            CrosshairColour::Magenta => "magenta",
            CrosshairColour::Black => "black",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        [
            CrosshairColour::Inverted,
            CrosshairColour::White,
            CrosshairColour::Red,
            CrosshairColour::Orange,
            CrosshairColour::Yellow,
            CrosshairColour::Green,
            CrosshairColour::Cyan,
            CrosshairColour::Blue,
            CrosshairColour::Magenta,
            CrosshairColour::Black,
        ]
        .into_iter()
        .find(|colour| colour.name() == name)
    }

    pub fn next(self) -> Self {
        match self {
            CrosshairColour::Inverted => CrosshairColour::White,
            CrosshairColour::White => CrosshairColour::Red,
            CrosshairColour::Red => CrosshairColour::Orange,
            CrosshairColour::Orange => CrosshairColour::Yellow,
            CrosshairColour::Yellow => CrosshairColour::Green,
            CrosshairColour::Green => CrosshairColour::Cyan,
            CrosshairColour::Cyan => CrosshairColour::Blue,
            CrosshairColour::Blue => CrosshairColour::Magenta,
            CrosshairColour::Magenta => CrosshairColour::Black,
            CrosshairColour::Black => CrosshairColour::Inverted,
        }
    }

    pub fn is_solid(self) -> bool {
        self != CrosshairColour::Inverted
    }

    /// Next colour excluding Inverted (Horizon's `step_solid`).
    pub fn next_solid(self) -> Self {
        let next = self.next();
        if next == CrosshairColour::Inverted {
            CrosshairColour::White
        } else {
            next
        }
    }

    pub fn argb(self) -> u32 {
        match self {
            CrosshairColour::Inverted | CrosshairColour::White => 0xFFFF_FFFF,
            CrosshairColour::Red => 0xFFFF_0000,
            CrosshairColour::Orange => 0xFFFF_A020,
            CrosshairColour::Yellow => 0xFFFF_FF40,
            CrosshairColour::Green => 0xFF40_FF40,
            CrosshairColour::Cyan => 0xFF40_FFFF,
            CrosshairColour::Blue => 0xFF40_80FF,
            CrosshairColour::Magenta => 0xFFFF_40FF,
            CrosshairColour::Black => 0xFF00_0000,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CrosshairSettings {
    pub custom: bool,
    pub shape: CrosshairShape,
    /// Arm length in GUI pixels.
    pub size: u32,
    pub gap: u32,
    pub thickness: u32,
    pub colour: CrosshairColour,
    pub outline: bool,
    pub dot: bool,
    /// Colour while aiming at a living entity; `None` keeps `colour`.
    pub hover: Option<CrosshairColour>,
}

impl Default for CrosshairSettings {
    fn default() -> Self {
        Self {
            custom: false,
            shape: CrosshairShape::Cross,
            size: CROSSHAIR_SIZE_DEFAULT,
            gap: CROSSHAIR_GAP_DEFAULT,
            thickness: CROSSHAIR_THICKNESS_DEFAULT,
            colour: CrosshairColour::Inverted,
            outline: false,
            dot: false,
            hover: None,
        }
    }
}

impl CrosshairSettings {
    pub fn effective_colour(self, on_living_entity: bool) -> CrosshairColour {
        if on_living_entity {
            self.hover.unwrap_or(self.colour)
        } else {
            self.colour
        }
    }

    /// Pixels of the shape and its optional centre dot.
    pub fn mask(&self) -> Mask {
        let mut m = Mask([0; 64]);
        let t = self.thickness.clamp(
            CROSSHAIR_THICKNESS_MIN,
            CROSSHAIR_THICKNESS_MAX,
        ) as i32;
        // A thickness band centred on the middle pixel (the extra pixel of an even one
        // below and right).
        let (lo, hi) = (-(t - 1) / 2, -(t - 1) / 2 + t - 1);
        let size = self.size.clamp(CROSSHAIR_SIZE_MIN, CROSSHAIR_SIZE_MAX) as i32;
        let gap = self.gap.min(CROSSHAIR_GAP_MAX) as i32;
        let (near, far) = (hi + 1 + gap, hi + gap + size);
        let (near_neg, far_neg) = (lo - 1 - gap, lo - gap - size);
        match self.shape {
            CrosshairShape::Cross | CrosshairShape::T => {
                m.rect(near, lo, far, hi);
                m.rect(far_neg, lo, near_neg, hi);
                m.rect(lo, near, hi, far);
                if self.shape == CrosshairShape::Cross {
                    m.rect(lo, far_neg, hi, near_neg);
                }
                if gap == 0 {
                    m.rect(lo, lo, hi, hi);
                }
            }
            CrosshairShape::X => {
                for d in gap + 1..=gap + size {
                    for (sx, sy) in [(1, 1), (1, -1), (-1, 1), (-1, -1)] {
                        let (x, y) = (sx * d, sy * d);
                        m.rect(x + lo, y + lo, x + hi, y + hi);
                    }
                }
                if gap == 0 {
                    m.rect(lo, lo, hi, hi);
                }
            }
            CrosshairShape::Circle | CrosshairShape::Square => {
                let outer = gap + size;
                let inner = outer - t;
                for y in -outer..=outer {
                    for x in -outer..=outer {
                        let inside = |r: i32| match self.shape {
                            CrosshairShape::Circle => {
                                let d = ((x * x + y * y) as f32).sqrt();
                                d <= r as f32 + 0.5
                            }
                            _ => x.abs().max(y.abs()) <= r,
                        };
                        if inside(outer) && !inside(inner) {
                            m.set(x, y);
                        }
                    }
                }
            }
            CrosshairShape::Dot => {}
        }
        if self.dot || self.shape == CrosshairShape::Dot {
            m.rect(lo, lo, hi, hi);
        }
        m
    }
}

/// Pixels on a 64x64 grid centred on bit 32 of row 32 (the middle pixel of vanilla's 15x15
/// sprite): bit `x` of row `y` is the pixel `x - 32`, `y - 32` from it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Mask(pub [u64; 64]);

const MASK_CENTRE: i32 = 32;

impl Mask {
    fn set(&mut self, x: i32, y: i32) {
        let (gx, gy) = (x + MASK_CENTRE, y + MASK_CENTRE);
        if (0..64).contains(&gx) && (0..64).contains(&gy) {
            self.0[gy as usize] |= 1 << gx;
        }
    }

    fn rect(&mut self, x0: i32, y0: i32, x1: i32, y1: i32) {
        for y in y0..=y1 {
            for x in x0..=x1 {
                self.set(x, y);
            }
        }
    }

    pub fn get(&self, x: i32, y: i32) -> bool {
        let (gx, gy) = (x + MASK_CENTRE, y + MASK_CENTRE);
        (0..64).contains(&gx) && (0..64).contains(&gy) && self.0[gy as usize] >> gx & 1 == 1
    }

    /// Pixels in the eight-neighbourhood of this mask that are not in it.
    pub fn rim(&self) -> Mask {
        let mut grown = [0u64; 64];
        for (y, &row) in self.0.iter().enumerate() {
            let spread = row | row << 1 | row >> 1;
            for dy in [y.wrapping_sub(1), y, y + 1] {
                if let Some(g) = grown.get_mut(dy) {
                    *g |= spread;
                }
            }
        }
        for (g, &row) in grown.iter_mut().zip(&self.0) {
            *g &= !row;
        }
        Mask(grown)
    }

    /// Each row's runs of set pixels as `(x0, y, x1)` offsets from the centre, `x1` exclusive.
    pub fn runs(&self) -> impl Iterator<Item = (i32, i32, i32)> + '_ {
        self.0.iter().enumerate().flat_map(|(y, &row)| {
            let mut bits = row;
            std::iter::from_fn(move || {
                if bits == 0 {
                    return None;
                }
                let start = bits.trailing_zeros();
                let len = (bits >> start).trailing_ones();
                bits &= !((((1u128 << len) - 1) as u64) << start);
                let y = y as i32 - MASK_CENTRE;
                let x0 = start as i32 - MASK_CENTRE;
                Some((x0, y, x0 + len as i32))
            })
        })
    }
}

/// Draws the vanilla sprite when the custom crosshair is off, else the configured shape centered
/// where vanilla's 15x15 sprite sits.
pub(crate) fn draw_crosshair(
    p: &mut Painter,
    vw: f32,
    vh: f32,
    settings: CrosshairSettings,
    on_living_entity: bool,
) {
    let left = ((vw - 15.0) / 2.0).floor();
    let top = ((vh - 15.0) / 2.0).floor();
    if !settings.custom {
        p.sprite("hud/crosshair", left, top, 15.0, 15.0);
        return;
    }
    let colour = settings.effective_colour(on_living_entity);
    let (cx, cy) = (left + 7.0, top + 7.0);
    let mask = settings.mask();
    if settings.outline {
        let rim = mask.rim();
        for (x0, y, x1) in rim.runs() {
            p.fill(
                cx + x0 as f32,
                cy + y as f32,
                (x1 - x0) as f32,
                1.0,
                0xFF00_0000,
            );
        }
    }
    let invert = colour == CrosshairColour::Inverted;
    let argb = colour.argb();
    for (x0, y, x1) in mask.runs() {
        let (x, y, w) = (cx + x0 as f32, cy + y as f32, (x1 - x0) as f32);
        if invert {
            p.invert_rect(x, y, w, 1.0);
        } else {
            p.fill(x, y, w, 1.0, argb);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picture(m: &Mask, r: i32) -> Vec<String> {
        (-r..=r)
            .map(|y| {
                (-r..=r)
                    .map(|x| if m.get(x, y) { '#' } else { '.' })
                    .collect()
            })
            .collect()
    }

    #[test]
    fn default_crosshair_covers_vanillas_sprite() {
        let m = CrosshairSettings::default().mask();
        for y in -7..=7 {
            for x in -7..=7 {
                assert_eq!(m.get(x, y), x == 0 || y == 0, "({x}, {y})");
            }
        }
        assert!(!m.get(8, 0) && !m.get(0, -8));
        assert_eq!(m.runs().count(), 15);
    }

    #[test]
    fn gap_thickness_shapes_and_dot_change_the_pixels() {
        let c = CrosshairSettings {
            size: 2,
            gap: 1,
            ..Default::default()
        };
        assert_eq!(
            picture(&c.mask(), 3),
            [
                "...#...", "...#...", ".......", "##...##", ".......", "...#...", "...#...",
            ]
        );
        let dotted = CrosshairSettings { dot: true, ..c };
        assert!(dotted.mask().get(0, 0));
        let t = CrosshairSettings {
            shape: CrosshairShape::T,
            size: 2,
            ..Default::default()
        };
        assert!(!t.mask().get(0, -2) && t.mask().get(0, 2));
        let x = CrosshairSettings {
            shape: CrosshairShape::X,
            size: 2,
            ..Default::default()
        };
        assert!(x.mask().get(2, 2) && x.mask().get(-2, -2));
        let circle = CrosshairSettings {
            shape: CrosshairShape::Circle,
            size: 4,
            ..Default::default()
        };
        assert!(circle.mask().get(4, 0) && !circle.mask().get(1, 1));
        let square = CrosshairSettings {
            shape: CrosshairShape::Square,
            size: 4,
            ..Default::default()
        };
        assert!(square.mask().get(4, 4));
        let dot = CrosshairSettings {
            shape: CrosshairShape::Dot,
            ..Default::default()
        };
        assert!(dot.mask().get(0, 0) && !dot.mask().get(1, 0));
        let thick = CrosshairSettings {
            thickness: 3,
            size: 2,
            ..Default::default()
        };
        assert!(thick.mask().get(-1, 1) && thick.mask().get(1, -1));
    }

    #[test]
    fn outline_rim_surrounds_without_covering_the_shape() {
        let m = CrosshairSettings::default().mask();
        let rim = m.rim();
        assert!(!rim.get(0, 0));
        assert!(rim.get(0, 1) && rim.get(1, 1) && rim.get(1, 0));
        assert!(!rim.get(2, 2));
    }

    #[test]
    fn entity_colour_overrides_only_on_a_living_target() {
        let c = CrosshairSettings {
            colour: CrosshairColour::Green,
            hover: Some(CrosshairColour::Red),
            ..Default::default()
        };
        assert_eq!(c.effective_colour(false), CrosshairColour::Green);
        assert_eq!(c.effective_colour(true), CrosshairColour::Red);
        let none = CrosshairSettings {
            custom: true,
            colour: CrosshairColour::Inverted,
            hover: None,
            ..Default::default()
        };
        assert_eq!(none.effective_colour(true), CrosshairColour::Inverted);
        for colour in [
            CrosshairColour::Inverted,
            CrosshairColour::White,
            CrosshairColour::Red,
            CrosshairColour::Orange,
            CrosshairColour::Yellow,
            CrosshairColour::Green,
            CrosshairColour::Cyan,
            CrosshairColour::Blue,
            CrosshairColour::Magenta,
            CrosshairColour::Black,
        ] {
            assert_eq!(CrosshairColour::from_name(colour.name()), Some(colour));
        }
    }
}