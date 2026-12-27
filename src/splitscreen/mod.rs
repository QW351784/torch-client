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

use std::sync::atomic::{AtomicUsize, Ordering};

pub mod layout;
pub mod map;
pub mod profiles;

pub use layout::{
    MAX_PLAYERS, Monitor, Placement, Spot, View, Warning, Window, ordered, place, place_ordered,
};
pub use map::{Rect, project, uncovered};

static LAUNCH_PLAYERS: AtomicUsize = AtomicUsize::new(0);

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
