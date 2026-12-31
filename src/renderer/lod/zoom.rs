//! Finer far terrain inside a zoomed view (Horizon `lodZoomDetail`,
//! LGPL-3.0-or-later). Straight port of `lod::ZoomAim` for Torch's tile quadtree.

use super::tile::TilePos;

/// The most a zoomed view may split past its unzoomed plan.
pub const MAX_ZOOM_BOOST: i32 = 3;
/// Yaw is rounded to this many degrees so turning the mouse does not rebuild
/// the quadtree every frame. The cone is widened by as much.
pub const ZOOM_YAW_STEP: f32 = 5.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ZoomAim {
    /// View direction in x/z, in thousandths of a unit vector.
    dir: [i32; 2],
    /// Cosine of the cone's half-angle, in thousandths.
    cos_half: i32,
    /// How many times further than the unzoomed plan a covered tile may split.
    boost: i32,
}

impl ZoomAim {
    /// `fov_degrees` is the zoomed field of view and `magnification` how many
    /// times the view is magnified (1 when not zoomed). `None` when the zoom is
    /// too slight to be worth replanning for.
    ///
    /// `yaw` uses Torch's camera convention: at yaw 0 the camera looks toward
    /// -Z (Horizon looks toward +Z, hence the sign difference on z).
    pub fn new(yaw: f32, fov_degrees: f32, magnification: f32) -> Option<Self> {
        if !magnification.is_finite() || !fov_degrees.is_finite() || fov_degrees <= 0.0 {
            return None;
        }
        let boost = (magnification.round() as i64).clamp(1, i64::from(MAX_ZOOM_BOOST)) as i32;
        if boost < 2 {
            return None;
        }
        let half = (fov_degrees * 0.75 + ZOOM_YAW_STEP).clamp(5.0, 90.0);
        let radians = ((yaw / ZOOM_YAW_STEP).round() * ZOOM_YAW_STEP).to_radians();
        let thousandths = |v: f32| (v * 1000.0).round() as i32;
        Some(Self {
            dir: [thousandths(-radians.sin()), thousandths(-radians.cos())],
            cos_half: thousandths(half.to_radians().cos()),
            boost,
        })
    }

    pub fn boost(self) -> i32 {
        self.boost
    }

    /// Whether the zoom cone reaches `pos`; a tile holding the camera is
    /// always inside.
    pub fn covers(self, pos: TilePos, eye: (f64, f64)) -> bool {
        let size = f64::from(pos.width());
        let (ox, oz) = pos.corner();
        let (ox, oz) = (f64::from(ox), f64::from(oz));
        if eye.0 >= ox && eye.0 < ox + size && eye.1 >= oz && eye.1 < oz + size {
            return true;
        }
        let half = size / 2.0;
        let cx = ox + half - eye.0;
        let cz = oz + half - eye.1;
        let distance = (cx * cx + cz * cz).sqrt();
        let radius = half * std::f64::consts::SQRT_2;
        if distance <= radius {
            return true;
        }
        let dir = [
            f64::from(self.dir[0]) / 1000.0,
            f64::from(self.dir[1]) / 1000.0,
        ];
        let cos = (cx * dir[0] + cz * dir[1]) / distance;
        let sin = (1.0 - cos * cos).max(0.0).sqrt();
        let radius_sin = (radius / distance).min(1.0);
        let radius_cos = (1.0 - radius_sin * radius_sin).max(0.0).sqrt();
        cos * radius_cos + sin * radius_sin >= f64::from(self.cos_half) / 1000.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pos(x: i32, z: i32, level: u8) -> TilePos {
        TilePos { level, x, z }
    }

    #[test]
    fn zoom_aim_cone_splits_terrain_finer() {
        use super::super::tile::select;
        let bands = [384.0, 640.0, 1152.0];
        let eye = (0.0, 0.0);
        let aim = ZoomAim::new(0.0, 7.0, 8.0).unwrap();
        let plain = select(eye, 3072.0, bands, &[], None);
        let zoomed = select(eye, 3072.0, bands, &[], Some(aim));
        assert!(zoomed.len() > plain.len());
        let finest = |tiles: &[TilePos]| tiles.iter().filter(|t| t.level == 0).count();
        assert!(finest(&zoomed) > finest(&plain));
    }

    #[test]
    fn zoom_aim_needs_a_real_zoom() {
        assert_eq!(ZoomAim::new(0.0, 70.0, 1.0), None);
        assert_eq!(ZoomAim::new(0.0, 60.0, 1.2), None);
        let aim = ZoomAim::new(0.0, 35.0, 2.0).unwrap();
        assert_eq!(aim.boost(), 2);
        assert_eq!(
            ZoomAim::new(0.0, 7.0, 10.0).unwrap().boost(),
            MAX_ZOOM_BOOST
        );
        assert_eq!(ZoomAim::new(0.0, f32::NAN, 4.0), None);
        assert_eq!(ZoomAim::new(0.0, 0.0, 4.0), None);
        assert_eq!(ZoomAim::new(0.0, 70.0, f32::INFINITY), None);
    }

    #[test]
    fn zoom_aim_covers_only_the_view_cone() {
        let aim = ZoomAim::new(0.0, 7.0, 10.0).unwrap();
        let eye = (0.0, 0.0);
        // Torch yaw 0 looks toward -Z, so negative z is ahead.
        let ahead = pos(0, -3, 0);
        let behind = pos(0, 3, 0);
        let side = pos(3, 0, 0);
        assert!(aim.covers(ahead, eye));
        assert!(!aim.covers(behind, eye));
        assert!(!aim.covers(side, eye));
        // The tile containing the camera is always included.
        assert!(aim.covers(pos(0, 0, 0), (1.0, 2.0)));
        // Rounding smooths small yaw changes but not large turns.
        assert_eq!(ZoomAim::new(0.0, 7.0, 10.0), ZoomAim::new(1.0, 7.0, 10.0));
        assert_ne!(ZoomAim::new(0.0, 7.0, 10.0), ZoomAim::new(20.0, 7.0, 10.0));
    }
}
