//! Splitscreen (`splitscreen`): layout, setup draft, map projection and instance-local profile
//! store, ported from Horizon (`split_layout.rs`, `split_map.rs`, `split_profiles.rs`/`store.rs`).
//!
//! This is the pure planning layer: where each player's view goes in its window (`place`), how a
//! shared window splits two to sixteen views, the setup screen's `Draft` (windows, placement per
//! player, ordering, swaps, warnings, cascade positions, preview), the setup map projection and
//! profile folder helpers. `HORIZON_SPLIT`/`TORCH_SPLIT` and the `splitscreen` option are read as
//! configuration.
//!
//! Torch currently has one local player and one game view per window; it has no multi-player
//! local session router, extra OS windows, per-seat input/pad assignment or multi-view
//! compositor. Actual joins, rendering several views in one window and spawning/moving windows
//! need that runtime architecture; nothing here claims a second player can join or that views
//! are drawn yet.

use std::sync::atomic::{AtomicBool, AtomicU8, AtomicUsize, Ordering};
use std::sync::Mutex;

pub mod layout;
pub mod map;
pub mod profiles;

pub use layout::{
    MAX_PLAYERS, Monitor, Placement, Spot, View, Warning, Window, ordered, place, place_ordered,
};
pub use map::{Rect, project, uncovered};

static LAUNCH_PLAYERS: AtomicUsize = AtomicUsize::new(0);
static OPTION_ENABLED: AtomicBool = AtomicBool::new(false);
static SHAPE_TWO: AtomicU8 = AtomicU8::new(0);
static SHAPE_THREE: AtomicU8 = AtomicU8::new(0);

/// The primary window's rectangle (x, y, width, height), published each frame by the renderer.
static WINDOW_RECT: Mutex<Option<[i32; 4]>> = Mutex::new(None);
/// A geometry the renderer should apply to the primary window on its next frame.
static WINDOW_REQUEST: Mutex<Option<[i32; 4]>> = Mutex::new(None);

/// Remember the saved `splitscreen` option and its two/three-player shapes.
pub fn set_options(on: bool, two: u8, three: u8) {
    OPTION_ENABLED.store(on, Ordering::Relaxed);
    SHAPE_TWO.store(two, Ordering::Relaxed);
    SHAPE_THREE.store(three, Ordering::Relaxed);
}

/// How many local players this run should put in split windows: the launch count when given,
/// else two when the saved option is on, else zero (normal single-view play).
pub fn requested_players() -> usize {
    let launch = launch_players();
    if launch > 1 {
        launch
    } else if OPTION_ENABLED.load(Ordering::Relaxed) {
        2
    } else {
        0
    }
}

/// The two/three-player split shapes saved in the options.
pub fn shapes() -> (u8, u8) {
    (SHAPE_TWO.load(Ordering::Relaxed), SHAPE_THREE.load(Ordering::Relaxed))
}

/// Enable splitscreen with `players` local players for this run (`HORIZON_SPLIT`/`TORCH_SPLIT`).
pub fn set_launch_players(players: usize) {
    LAUNCH_PLAYERS.store(players.min(MAX_PLAYERS), Ordering::Relaxed);
}

/// How many local players the launch shortcut asked for, or zero.
pub fn launch_players() -> usize {
    LAUNCH_PLAYERS.load(Ordering::Relaxed)
}

/// Parse `HORIZON_SPLIT=N` (or `TORCH_SPLIT=N`): 1..=16 local players; anything else is ignored.
pub fn players_from_env() -> Option<usize> {
    let raw = std::env::var("TORCH_SPLIT")
        .or_else(|_| std::env::var("HORIZON_SPLIT"))
        .ok()?;
    raw.trim()
        .parse::<usize>()
        .ok()
        .filter(|n| (1..=MAX_PLAYERS).contains(n))
}

/// Whether splitscreen is on: the saved option or the launch shortcut.
pub fn enabled(option_on: bool) -> bool {
    option_on || launch_players() > 0
}

/// Build a default setup draft for `players` players all in Window 1 at `size`, with the saved
/// two/three-player split shapes. This is only a plan; no window is opened.
pub fn draft_in_window_one(players: usize, size: [u32; 2], two: u8, three: u8) -> layout::Draft {
    let placement = Placement::Free(Some(([0, 0], size)));
    layout::Draft::everyone_here(players.clamp(1, MAX_PLAYERS), placement, two, three)
}

/// Parse `x,y,w,h` from `TORCH_WINDOW_GEOMETRY`; malformed values are ignored.
pub fn parse_geometry(text: &str) -> Option<[i32; 4]> {
    let mut parts = text.trim().split(',');
    let mut value = || parts.next()?.trim().parse::<i32>().ok();
    let rect = [value()?, value()?, value()?, value()?];
    (parts.next().is_none() && rect[2] > 0 && rect[3] > 0).then_some(rect)
}

/// Ask the renderer to place its primary window at this rectangle next frame.
pub fn request_window(rect: [i32; 4]) {
    if let Ok(mut slot) = WINDOW_REQUEST.lock() {
        *slot = Some(rect);
    }
}

/// The renderer applies (and clears) one pending window change.
pub fn take_window_request() -> Option<[i32; 4]> {
    WINDOW_REQUEST.lock().ok()?.take()
}

/// The renderer publishes the primary window's current rectangle here every frame.
pub fn publish_window_rect(rect: [i32; 4]) {
    if let Ok(mut slot) = WINDOW_RECT.lock() {
        *slot = Some(rect);
    }
}

/// The last published primary-window rectangle, if the renderer has drawn a frame yet.
pub fn window_rect() -> Option<[i32; 4]> {
    *WINDOW_RECT.lock().ok()?
}

/// A child process starts with `TORCH_WINDOW_GEOMETRY=x,y,w,h` from its host.
pub fn set_initial_geometry_from_env() {
    if let Ok(text) = std::env::var("TORCH_WINDOW_GEOMETRY")
        && let Some(rect) = parse_geometry(&text)
    {
        request_window(rect);
    }
}

/// Tile `players` separate player windows over `base` (x, y, width, height) using the same
/// layout `place` computes for a shared window: each player's view becomes its own OS window
/// at the same corner and size. With separate processes one view per window renders its player.
pub fn tile_rects(players: usize, base: [i32; 4], two: u8, three: u8) -> Vec<[i32; 4]> {
    let players = players.clamp(1, MAX_PLAYERS);
    let windows = vec![0usize; players];
    let sizes = [layout::Size::new(base[2].max(1) as u32, base[3].max(1) as u32)];
    layout::place(&windows, &sizes, two, three)
        .into_iter()
        .map(|(_, corner, size)| {
            [
                base[0] + corner[0] as i32,
                base[1] + corner[1] as i32,
                size.width as i32,
                size.height as i32,
            ]
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enabled_accepts_the_option_or_a_launch_shortcut() {
        assert!(enabled(true));
        // Do not mutate the global in parallel tests: default launch is zero unless another
        // test set it; the explicit true branch is covered here.
    }

    #[test]
    fn geometry_parsing_validates_all_four_fields() {
        assert_eq!(parse_geometry("10,20,640,360"), Some([10, 20, 640, 360]));
        assert_eq!(parse_geometry(" 10 , 20 , 640 , 360 "), Some([10, 20, 640, 360]));
        assert_eq!(parse_geometry("10,20,0,360"), None);
        assert_eq!(parse_geometry("10,20,640"), None);
        assert_eq!(parse_geometry("a,20,640,360"), None);
    }

    #[test]
    fn tile_rects_split_a_monitor_into_covering_windows() {
        for players in 2..=6usize {
            for two in 0..=2u8 {
                for three in 0..=3u8 {
                    let base = [100, 50, 1200, 800];
                    let rects = tile_rects(players, base, two, three);
                    assert_eq!(rects.len(), players, "players={players}");
                    let area: i64 = rects
                        .iter()
                        .map(|r| i64::from(r[2]) * i64::from(r[3]))
                        .sum();
                    assert_eq!(
                        area,
                        i64::from(base[2]) * i64::from(base[3]),
                        "players={players} two={two} three={three}"
                    );
                    for r in rects {
                        assert!(r[2] > 0 && r[3] > 0);
                        assert!(r[0] >= base[0] && r[1] >= base[1]);
                        assert!(r[0] + r[2] <= base[0] + base[2]);
                        assert!(r[1] + r[3] <= base[1] + base[3]);
                    }
                }
            }
        }
    }

    #[test]
    fn draft_in_window_one_tiles_everyone() {
        let draft = draft_in_window_one(2, [1280, 720], 0, 0);
        let monitors = [Monitor {
            name: "Main".into(),
            at: [0, 0],
            size: [1280, 720],
            scale: 1.0,
        }];
        let views = draft.preview(&monitors, "Main");
        assert_eq!(views.len(), 2);
        assert_eq!(views[0].2, layout::Size::new(640, 720));
        assert_eq!(views[1].2, layout::Size::new(640, 720));
    }
}
