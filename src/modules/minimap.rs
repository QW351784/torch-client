//! Minimap HUD (Horizon `native_minimap`, LGPL-3.0-or-later).
//!
//! A small corner map built from 16x16 per-chunk tiles of vanilla map colours,
//! height and water depth. Tiles are scanned nearest-first within a small
//! budget, then a rotated/scaled 32x32 pixel image is composed from the cached
//! tiles with the map item's height shading and water dithering.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use azalea::block::BlockState;
use azalea_core::heightmap_kind::HeightmapKind;
use azalea_core::position::{BlockPos, ChunkBlockPos, ChunkPos};

use super::registry::{Id, minimap as setting};
use super::store;
use crate::gui::Snapshot;
use crate::gui::painter::Painter;
use crate::renderer::dimension::{Dimension, current as current_dimension};
use crate::renderer::frame_view::FrameView;
use crate::util::map_color::{block_map_color, rgba_from_packed_id};

/// GUI pixels of the map itself; the HUD panel adds a two pixel frame.
const MAP_SIZE: f32 = 64.0;
const FRAME: f32 = 2.0;
pub const WIDTH: f32 = MAP_SIZE + FRAME * 2.0;
pub const HEIGHT: f32 = MAP_SIZE + FRAME * 2.0;

/// Texels in the composed map image; each texel is drawn as a 2x2 GUI pixel.
const PIXELS: usize = 32;
const CELL: f32 = MAP_SIZE / PIXELS as f32;

/// Marks a column the map cuts through (a wall at the player's height).
const WALL: u8 = 0x80;
const WATER: u8 = 12;
const LAVA: u8 = 4;

/// A changed chunk is rescanned at most this often.
const RESCAN: Duration = Duration::from_secs(1);
/// Tile scans run at most this often, within this per-pass budget.
const SCAN_INTERVAL: Duration = Duration::from_millis(80);
const SCAN_BUDGET: Duration = Duration::from_millis(2);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Layer {
    Surface,
    Below(i32),
}

#[derive(Clone)]
struct Tile {
    color: [u8; 256],
    height: [i16; 256],
    depth: [u8; 256],
    version: u64,
    layer: Layer,
    scanned: Instant,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct View {
    x: f64,
    z: f64,
    yaw: f32,
    rotate: bool,
    blocks_per_pixel: f32,
}

impl View {
    fn differs(&self, other: &View) -> bool {
        let moved = ((self.x - other.x).abs().max((self.z - other.z).abs()) as f32)
            >= self.blocks_per_pixel / 4.0;
        let turned = self.rotate && (self.yaw - other.yaw).abs() >= 0.5;
        moved
            || turned
            || self.rotate != other.rotate
            || self.blocks_per_pixel != other.blocks_per_pixel
    }

    /// The world's right and forward directions as the map's x and up.
    fn axes(&self) -> ([f64; 2], [f64; 2]) {
        if !self.rotate {
            return ([1.0, 0.0], [0.0, -1.0]);
        }
        let (s, c) = f64::from(self.yaw).to_radians().sin_cos();
        ([-c, -s], [-s, c])
    }
}

struct MiniState {
    tiles: HashMap<(i32, i32), Tile>,
    dim: Option<Dimension>,
    composed: Option<View>,
    pixels: [u32; PIXELS * PIXELS],
    valid: bool,
    changed: bool,
    last_scan: Option<Instant>,
    arrow: (f32, bool),
}

impl MiniState {
    fn new() -> Self {
        Self {
            tiles: HashMap::new(),
            dim: None,
            composed: None,
            pixels: [0; PIXELS * PIXELS],
            valid: false,
            changed: true,
            last_scan: None,
            arrow: (0.0, false),
        }
    }

    fn clear_world(&mut self, dim: Dimension) {
        self.tiles.clear();
        self.composed = None;
        self.valid = false;
        self.changed = true;
        self.dim = Some(dim);
    }

    fn column(&self, x: i32, z: i32) -> Option<(u8, i16, u8)> {
        let tile = self.tiles.get(&(x >> 4, z >> 4))?;
        let i = ((z & 15) * 16 + (x & 15)) as usize;
        Some((tile.color[i], tile.height[i], tile.depth[i]))
    }

    fn compose(&mut self, view: View) {
        if !self.changed && self.valid && self.composed.is_some_and(|c| !view.differs(&c)) {
            return;
        }
        self.changed = false;
        self.composed = Some(view);
        self.valid = true;
        let (r, f) = view.axes();
        let bpp = f64::from(view.blocks_per_pixel);
        let half = PIXELS as f64 / 2.0;
        for j in 0..PIXELS {
            for i in 0..PIXELS {
                let index = j * PIXELS + i;
                if i == 0 || j == 0 || i == PIXELS - 1 || j == PIXELS - 1 {
                    self.pixels[index] = 0xE60A_0A0A;
                    continue;
                }
                let (u, v) = (i as f64 + 0.5 - half, j as f64 + 0.5 - half);
                let wx = view.x + bpp * (u * r[0] - v * f[0]);
                let wz = view.z + bpp * (u * r[1] - v * f[1]);
                let (x, z) = (wx.floor() as i32, wz.floor() as i32);
                let argb = match self.column(x, z) {
                    Some((color, height, depth)) if color & !WALL != 0 => {
                        let north = self
                            .column(x, z - 1)
                            .filter(|c| c.0 & !WALL != 0)
                            .map(|c| c.1);
                        let shade = brightness(color, height, north, depth, x.wrapping_add(z));
                        let [r, g, b, a] = rgba_from_packed_id(((color & !WALL) << 2) | shade);
                        u32::from(a) << 24 | u32::from(r) << 16 | u32::from(g) << 8 | u32::from(b)
                    }
                    _ => 0xC814_1414,
                };
                self.pixels[index] = argb;
            }
        }
    }

    fn scan_pass(
        &mut self,
        world: &azalea_world::World,
        center: (i32, i32),
        radius: i32,
        layer: Layer,
    ) {
        self.tiles.retain(|k, _| {
            (k.0 - center.0).abs() <= radius + 2
                && (k.1 - center.1).abs() <= radius + 2
                && world.chunks.get(&ChunkPos::new(k.0, k.1)).is_some()
        });
        let min_y = world.chunks.min_y();
        let height = world.chunks.height() as i32;
        let started = Instant::now();
        let mut scanned = 0u32;
        'rings: for ring in 0..=radius {
            for (dx, dz) in ring_offsets(ring) {
                let key = (center.0 + dx, center.1 + dz);
                let Some(chunk_arc) = world.chunks.get(&ChunkPos::new(key.0, key.1)) else {
                    continue;
                };
                let version = chunk_arc.read().version();
                let stale = match self.tiles.get(&key) {
                    None => true,
                    Some(t) => {
                        t.layer != layer || (t.version != version && t.scanned.elapsed() >= RESCAN)
                    }
                };
                if !stale {
                    continue;
                }
                let chunk = chunk_arc.read();
                let tile = scan_tile(
                    &chunk,
                    key.0 * 16,
                    key.1 * 16,
                    min_y,
                    height,
                    layer,
                    version,
                );
                if self.tiles.get(&key).is_none_or(|old| {
                    old.color != tile.color || old.height != tile.height || old.depth != tile.depth
                }) {
                    self.changed = true;
                }
                self.tiles.insert(key, tile);
                scanned += 1;
                if scanned > 0 && started.elapsed() >= SCAN_BUDGET {
                    break 'rings;
                }
            }
        }
    }
}

fn state() -> std::sync::MutexGuard<'static, MiniState> {
    static STATE: std::sync::OnceLock<Mutex<MiniState>> = std::sync::OnceLock::new();
    STATE
        .get_or_init(|| Mutex::new(MiniState::new()))
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// The map item's shading at scale 1: brighter facing a lower north neighbour,
/// darker facing a higher one, dithered; water by depth.
fn brightness(color: u8, height: i16, north: Option<i16>, depth: u8, parity: i32) -> u8 {
    if color & WALL != 0 {
        return 3;
    }
    let parity = f64::from(parity & 1);
    if color == WATER {
        let diff = f64::from(depth) * 0.1 + parity * 0.2;
        return if diff < 0.5 {
            2
        } else if diff > 0.9 {
            0
        } else {
            1
        };
    }
    let north = north.unwrap_or(height);
    let diff = f64::from(height - north) * 4.0 / 5.0 + (parity - 0.5) * 0.4;
    if diff > 0.6 {
        2
    } else if diff < -0.6 {
        0
    } else {
        1
    }
}

fn block_at(chunk: &azalea_world::Chunk, x: i32, y: i32, z: i32, min_y: i32) -> BlockState {
    chunk
        .get_block_state(
            &ChunkBlockPos::new((x & 15) as u8, y, (z & 15) as u8),
            min_y,
        )
        .unwrap_or(BlockState::AIR)
}

fn is_water(id: &str) -> bool {
    matches!(
        id,
        "water" | "bubble_column" | "kelp" | "kelp_plant" | "seagrass" | "tall_seagrass"
    )
}

fn is_lava(id: &str) -> bool {
    id == "lava"
}

fn is_thin_cover(id: &str) -> bool {
    matches!(
        id,
        "short_grass"
            | "tall_grass"
            | "fern"
            | "large_fern"
            | "vine"
            | "glow_lichen"
            | "hanging_roots"
            | "sweet_berry_bush"
            | "cave_vines"
            | "cave_vines_plant"
            | "weeping_vines"
            | "twisting_vines"
    )
}

/// `MapItem.update` for one column: the first block with a map colour going
/// down, water/lava over a fluid, and the water depth.
fn scan_column(
    chunk: &azalea_world::Chunk,
    x: i32,
    z: i32,
    min_y: i32,
    height: i32,
    layer: Layer,
) -> (u8, i16, u8) {
    let (lx, lz) = ((x & 15) as u8, (z & 15) as u8);
    let top_surface = chunk
        .heightmaps
        .get(&HeightmapKind::WorldSurface)
        .map(|h| h.get_highest_taken(lx, lz))
        .unwrap_or(min_y + height - 1)
        .clamp(min_y, min_y + height - 1);
    if let Layer::Below(head) = layer {
        let state = block_at(chunk, x, head, z, min_y);
        if !state.is_air() {
            let id = crate::blocks::block_name(state);
            let color = block_map_color(id);
            if color != 0 && !is_water(id) && !is_lava(id) {
                return (color | WALL, head as i16, 0);
            }
        }
    }
    let mut y = match layer {
        Layer::Surface => top_surface,
        Layer::Below(head) => head.min(top_surface),
    };
    while y >= min_y {
        let state = block_at(chunk, x, y, z, min_y);
        if state.is_air() {
            y -= 1;
            continue;
        }
        let id = crate::blocks::block_name(state);
        let mut color = block_map_color(id);
        if color == 0 {
            y -= 1;
            continue;
        }
        let mut depth = 0u8;
        if is_water(id) {
            let mut below = y - 1;
            while below >= min_y
                && is_water(crate::blocks::block_name(block_at(
                    chunk, x, below, z, min_y,
                )))
            {
                depth = depth.saturating_add(1);
                below -= 1;
            }
            depth = depth.saturating_add(1);
            color = WATER;
        } else if is_lava(id) {
            depth = 1;
            color = LAVA;
        }
        return (color, y as i16, depth);
    }
    (0, min_y as i16, 0)
}

fn scan_tile(
    chunk: &azalea_world::Chunk,
    base_x: i32,
    base_z: i32,
    min_y: i32,
    height: i32,
    layer: Layer,
    version: u64,
) -> Tile {
    let mut tile = Tile {
        color: [0; 256],
        height: [min_y as i16; 256],
        depth: [0; 256],
        version,
        layer,
        scanned: Instant::now(),
    };
    for lz in 0..16 {
        for lx in 0..16 {
            let (c, h, d) = scan_column(chunk, base_x + lx, base_z + lz, min_y, height, layer);
            let i = (lz * 16 + lx) as usize;
            tile.color[i] = c;
            tile.height[i] = h;
            tile.depth[i] = d;
        }
    }
    tile
}

fn ring_offsets(ring: i32) -> impl Iterator<Item = (i32, i32)> {
    (-ring..=ring).flat_map(move |dz| {
        (-ring..=ring)
            .filter(move |&dx| dx.abs() == ring || dz.abs() == ring)
            .map(move |dx| (dx, dz))
    })
}

fn roof_above(world: &azalea_world::World, x: i32, head: i32, z: i32) -> bool {
    let min_y = world.chunks.min_y();
    let max_y = min_y + world.chunks.height() as i32 - 1;
    let start = (head + 1).max(min_y);
    let end = (head + 32).min(max_y);
    if start > end {
        return false;
    }
    for y in start..=end {
        let Some(state) = world.chunks.get_block_state(BlockPos::new(x, y, z)) else {
            continue;
        };
        if state.is_air() {
            continue;
        }
        let name = crate::blocks::block_name(state);
        if is_water(name) || is_lava(name) || is_thin_cover(name) {
            continue;
        }
        return true;
    }
    false
}

/// Refresh the minimap for this frame. Safe to call when the module is off.
pub fn tick(view: &FrameView) {
    if !store().enabled(Id::Minimap) || !view.in_world {
        let mut st = state();
        st.tiles.clear();
        st.valid = false;
        st.composed = None;
        st.changed = true;
        st.dim = None;
        return;
    }
    let blocks_per_pixel = store().num(setting::ZOOM).clamp(0.5, 4.0);
    let rotate = store().flag(setting::ROTATE);
    let v = View {
        x: view.player_pos[0],
        z: view.player_pos[2],
        yaw: view.camera_yaw,
        rotate,
        blocks_per_pixel,
    };
    let dim = current_dimension();
    let head = (view.player_pos[1] + f64::from(view.eye_height)).floor() as i32;
    let (bx, bz) = (
        view.player_pos[0].floor() as i32,
        view.player_pos[2].floor() as i32,
    );
    let world = crate::client::tracking::current_world()
        .lock()
        .unwrap()
        .clone();
    let mut st = state();
    if st.dim != Some(dim) {
        st.clear_world(dim);
    }
    st.arrow = (v.yaw, rotate);
    let center = (bx >> 4, bz >> 4);
    let reach = PIXELS as f32 / 2.0 * blocks_per_pixel * std::f32::consts::SQRT_2;
    let radius = ((reach / 16.0).ceil() as i32 + 1).max(2);
    let scan_due = st.last_scan.is_none_or(|t| t.elapsed() >= SCAN_INTERVAL);
    if scan_due {
        st.last_scan = Some(Instant::now());
        if let Some(world) = world {
            let world = world.read();
            let has_ceiling = dim == Dimension::Nether;
            let covered = has_ceiling || roof_above(&world, bx, head, bz);
            let layer = if covered {
                Layer::Below(head)
            } else {
                Layer::Surface
            };
            st.scan_pass(&world, center, radius, layer);
        }
    }
    st.compose(v);
}

fn draw_arrow(p: &mut Painter, cx: f32, cy: f32, dir: (f32, f32), x0: f32, y0: f32) {
    let (fx, fy) = dir;
    let (rx, ry) = (-fy, fx);
    let inside = |a: f32, b: f32, grow: f32| {
        (a >= -3.5 - grow && a <= 1.0 && b.abs() <= 0.9 + grow)
            || (a > 1.0 && a <= 4.0 + grow && b.abs() <= (4.0 + grow - a) * 0.9 + grow * 0.4)
    };
    for oy in -5..=5 {
        for ox in -5..=5 {
            let px = cx + ox as f32;
            let py = cy + oy as f32;
            if px < x0 || py < y0 || px >= x0 + MAP_SIZE || py >= y0 + MAP_SIZE {
                continue;
            }
            let dx = px + 0.5 - cx;
            let dy = py + 0.5 - cy;
            let a = dx * fx + dy * fy;
            let b = dx * rx + dy * ry;
            if inside(a, b, 0.8) {
                p.fill(px, py, 1.0, 1.0, 0xF010_1010);
            } else if inside(a, b, 0.0) {
                p.fill(px, py, 1.0, 1.0, 0xFFFF_FFFF);
            }
        }
    }
}

pub fn draw(p: &mut Painter, _snap: &Snapshot) {
    let (pixels, arrow, valid) = {
        let st = state();
        (st.pixels, st.arrow, st.valid)
    };
    p.fill(0.0, 0.0, WIDTH, HEIGHT, 0xF010_1010);
    let (x0, y0) = (FRAME, FRAME);
    p.fill(x0, y0, MAP_SIZE, MAP_SIZE, 0x6000_0000);
    if valid {
        for j in 0..PIXELS {
            for i in 0..PIXELS {
                let argb = pixels[j * PIXELS + i];
                if argb >> 24 != 0 {
                    p.fill(x0 + i as f32 * CELL, y0 + j as f32 * CELL, CELL, CELL, argb);
                }
            }
        }
    }
    let dir = if arrow.1 {
        (0.0, -1.0)
    } else {
        let rad = arrow.0.to_radians();
        (-rad.sin(), rad.cos())
    };
    let center = x0 + MAP_SIZE / 2.0;
    draw_arrow(p, center, center, dir, x0, y0);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn axes_rotate_with_yaw() {
        let north_up = View {
            x: 0.0,
            z: 0.0,
            yaw: 0.0,
            rotate: false,
            blocks_per_pixel: 2.0,
        };
        assert_eq!(north_up.axes(), ([1.0, 0.0], [0.0, -1.0]));
        let turned = View {
            rotate: true,
            ..north_up
        };
        let (r, f) = turned.axes();
        assert_eq!(r, [-1.0, 0.0]);
        assert_eq!(f, [0.0, 1.0]);
    }

    #[test]
    fn shading_follows_the_map_item() {
        assert_eq!(brightness(1, 65, Some(64), 0, 0), 2);
        assert_eq!(brightness(1, 63, Some(64), 0, 1), 0);
        assert_eq!(brightness(1, 64, Some(64), 0, 0), 1);
        assert_eq!(brightness(WATER, 62, None, 1, 0), 2);
        assert_eq!(brightness(WATER, 62, None, 10, 0), 0);
        assert_eq!(brightness(1 | WALL, 0, None, 0, 0), 3);
        assert_eq!(rgba_from_packed_id((1 << 2) | 2), [127, 178, 56, 255]);
    }

    #[test]
    fn block_names_map_to_vanilla_colours() {
        assert_eq!(block_map_color("grass_block"), 1);
        assert_eq!(block_map_color("sand"), 2);
        assert_eq!(block_map_color("water"), 12);
        assert_eq!(block_map_color("stone"), 11);
        assert_eq!(block_map_color("oak_leaves"), 7);
        assert_eq!(block_map_color("oak_planks"), 13);
        assert_eq!(block_map_color("deepslate"), 59);
        assert_eq!(block_map_color("red_wool"), 28);
        assert_eq!(block_map_color("white_wool"), 8);
        assert_eq!(block_map_color("white_terracotta"), 36);
        assert_eq!(block_map_color("air"), 0);
        assert_eq!(block_map_color("glass"), 0);
    }
}
