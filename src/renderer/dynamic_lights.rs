//! Dynamic lights (Horizon `dynamicLights`, LGPL-3.0-or-later).
//!
//! Client-side only: items held by players/mobs, dropped items and entities on
//! fire light nearby terrain and entities. The 16 nearest sources within 96
//! blocks are sent to the terrain shader every frame; entity and hand lighting
//! sample the same list from Rust.

use std::sync::Mutex;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

use bevy::math::IVec3;

use crate::renderer::frame_view::FrameView;

pub const MAX_LIGHTS: usize = 16;
pub const RANGE: f64 = 96.0;

#[derive(Clone, Copy, Default)]
struct Source {
    pos: [f64; 3],
    level: f32,
}

#[derive(Clone, Copy)]
struct Stored {
    lights: [Source; MAX_LIGHTS],
    count: usize,
}

impl Default for Stored {
    fn default() -> Self {
        Stored {
            lights: [Source::default(); MAX_LIGHTS],
            count: 0,
        }
    }
}

static ENABLED: AtomicBool = AtomicBool::new(false);
static STORED: OnceLock<Mutex<Stored>> = OnceLock::new();

fn stored() -> &'static Mutex<Stored> {
    STORED.get_or_init(|| Mutex::new(Stored::default()))
}

fn lock() -> std::sync::MutexGuard<'static, Stored> {
    stored()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Map a held/dropped item id to the block-light level it emits.
pub fn item_light(id: &str) -> u8 {
    let id = id.rsplit(':').next().unwrap_or(id);
    match id {
        "torch" | "glow_berries" => 14,
        "lantern"
        | "glowstone"
        | "sea_lantern"
        | "jack_o_lantern"
        | "shroomlight"
        | "ochre_froglight"
        | "verdant_froglight"
        | "pearlescent_froglight"
        | "beacon"
        | "campfire"
        | "lava_bucket"
        | "fire_charge" => 15,
        "soul_torch" | "soul_lantern" | "soul_campfire" => 10,
        "redstone_torch" => 7,
        _ => 0,
    }
}

fn held_light(a: &str, b: &str) -> u8 {
    item_light(a).max(item_light(b))
}

/// Replace the active light list. `sources` is in world coordinates; only the
/// nearest [`MAX_LIGHTS`] within [`RANGE`] blocks of `camera` are kept.
fn set_sources(camera: [f64; 3], mut sources: Vec<Source>) {
    sources.retain(|s| s.level > 0.0);
    let dist2 = |s: &Source| {
        let dx = s.pos[0] - camera[0];
        let dy = s.pos[1] - camera[1];
        let dz = s.pos[2] - camera[2];
        dx * dx + dy * dy + dz * dz
    };
    sources.retain(|s| dist2(s) <= RANGE * RANGE);
    sources.sort_by(|a, b| dist2(a).total_cmp(&dist2(b)));
    let mut guard = lock();
    guard.count = sources.len().min(MAX_LIGHTS);
    guard.lights = [Source::default(); MAX_LIGHTS];
    for (dst, src) in guard.lights.iter_mut().zip(sources.iter()) {
        *dst = *src;
    }
}

pub fn clear() {
    ENABLED.store(false, Ordering::Relaxed);
    lock().count = 0;
}

/// Collect light sources from the current frame view and session.
pub fn collect(state: &crate::session::SharedState, view: &FrameView, enabled: bool) {
    ENABLED.store(enabled, Ordering::Relaxed);
    if !enabled {
        lock().count = 0;
        return;
    }
    let camera = view.camera_world;
    let cam = [camera.x, camera.y, camera.z];
    let mut sources = Vec::new();
    fn push_source(sources: &mut Vec<Source>, feet: [f64; 3], height: f64, level: u8) {
        if level == 0 {
            return;
        }
        sources.push(Source {
            pos: [feet[0], feet[1] + height * 0.5, feet[2]],
            level: f32::from(level),
        });
    }

    // Local player.
    let local_level = if view.local_body.on_fire {
        15
    } else {
        held_light(&view.local.main_hand.id, &view.local.off_hand.id)
    };
    push_source(
        &mut sources,
        view.player_lerp,
        f64::from(view.local_body.bounding_box[1]),
        local_level,
    );

    // Other players.
    for p in &state.session.other_players {
        let level = if p.body.on_fire {
            15
        } else {
            let held = p.anim.held();
            held_light(held[0].id, held[1].id)
        };
        push_source(
            &mut sources,
            p.anim.position(view.partial),
            f64::from(p.body.bounding_box[1]),
            level,
        );
    }

    // Mobs, dropped items and other drawn entities.
    for e in view.entities.iter() {
        let level = if e.display_fire() {
            15
        } else {
            let (main, off, item) = e.light_ids();
            held_light(main, off).max(item_light(item))
        };
        if level == 0 {
            continue;
        }
        push_source(
            &mut sources,
            e.position(view.partial),
            f64::from(e.bounding_box_height()),
            level,
        );
    }
    set_sources(cam, sources);
}

fn level_in(stored: &Stored, pos: [f64; 3]) -> u8 {
    let mut best = 0.0f32;
    for s in &stored.lights[..stored.count] {
        let dx = pos[0] - s.pos[0];
        let dy = pos[1] - s.pos[1];
        let dz = pos[2] - s.pos[2];
        let d = (dx * dx + dy * dy + dz * dz).sqrt() as f32;
        best = best.max(s.level - d);
    }
    best.clamp(0.0, 15.0).floor() as u8
}

/// Block-light level from dynamic sources at a world position (0 when off).
pub fn block_level_at(pos: [f64; 3]) -> u8 {
    if !ENABLED.load(Ordering::Relaxed) {
        return 0;
    }
    level_in(&lock(), pos)
}

fn terrain_uniform_in(
    stored: &Stored,
    origin: IVec3,
    enabled: bool,
) -> ([u32; 4], [[f32; 4]; MAX_LIGHTS]) {
    let mut lights = [[0.0f32; 4]; MAX_LIGHTS];
    let count = if enabled {
        for (dst, s) in lights.iter_mut().zip(stored.lights[..stored.count].iter()) {
            *dst = [
                (s.pos[0] - f64::from(origin.x)) as f32,
                (s.pos[1] - f64::from(origin.y)) as f32,
                (s.pos[2] - f64::from(origin.z)) as f32,
                s.level,
            ];
        }
        stored.count as u32
    } else {
        0
    };
    ([count, 0, 0, 0], lights)
}

/// `(count vec4, 16 light vec4s)` for the terrain uniform buffer. Positions are
/// relative to the terrain render origin, matching `world_position` in WGSL.
pub fn terrain_uniform(origin: IVec3) -> ([u32; 4], [[f32; 4]; MAX_LIGHTS]) {
    terrain_uniform_in(&lock(), origin, ENABLED.load(Ordering::Relaxed))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn item_levels_match_horizon_examples() {
        assert_eq!(item_light("torch"), 14);
        assert_eq!(item_light("minecraft:lantern"), 15);
        assert_eq!(item_light("soul_torch"), 10);
        assert_eq!(item_light("redstone_torch"), 7);
        assert_eq!(item_light("lava_bucket"), 15);
        assert_eq!(item_light("stone"), 0);
    }

    #[test]
    fn nearest_sixteen_and_falloff() {
        let mut stored = Stored::default();
        stored.count = 1;
        stored.lights[0] = Source {
            pos: [10.0, 64.0, 0.0],
            level: 15.0,
        };
        assert_eq!(level_in(&stored, [10.0, 64.0, 0.0]), 15);
        assert_eq!(level_in(&stored, [13.0, 64.0, 0.0]), 12);
        assert_eq!(level_in(&stored, [30.0, 64.0, 0.0]), 0);
        let (count, lights) = terrain_uniform_in(&stored, IVec3::new(0, 64, 0), true);
        assert_eq!(count[0], 1);
        assert_eq!(&lights[0][..3], &[10.0, 0.0, 0.0]);
        let (off, _) = terrain_uniform_in(&stored, IVec3::new(0, 64, 0), false);
        assert_eq!(off[0], 0);

        let mut sources = Vec::new();
        for i in 0..20 {
            sources.push(Source {
                pos: [f64::from(i), 0.0, 0.0],
                level: 15.0,
            });
        }
        sources.push(Source {
            pos: [500.0, 0.0, 0.0],
            level: 15.0,
        });
        let mut guard = Stored::default();
        sources.retain(|s| {
            let dx = s.pos[0];
            let dy = s.pos[1];
            let dz = s.pos[2];
            dx * dx + dy * dy + dz * dz <= RANGE * RANGE
        });
        sources.sort_by(|a, b| a.pos[0].total_cmp(&b.pos[0]));
        guard.count = sources.len().min(MAX_LIGHTS);
        for (dst, src) in guard.lights.iter_mut().zip(sources.iter()) {
            *dst = *src;
        }
        assert_eq!(guard.count, 16);
        assert_eq!(guard.lights[0].pos[0], 0.0);
        assert_eq!(guard.lights[15].pos[0], 15.0);
    }
}
