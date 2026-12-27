//! Cosmetic items that Torch draws on players: hats, back items, shoulder pets,
//! name tag styles, emotes, companions, trails and auras.
//!
//! This is the local, service-free part of Horizon's cosmetics system imported
//! into Torch: item files, poses, emotes, effects, preferences, the CPU preview
//! renderer and the local folder transport (`HORIZON_COSMETICS_LOCAL`). The
//! online cosmetics service and account session are intentionally not included;
//! local items never require or fake an account.

mod emote;
mod fx;
mod item;
mod local;
mod pose;

pub mod follow;
pub mod mark;
pub mod prefs;
pub mod preview;
pub mod trail;
pub mod viewer;

pub use emote::{
    BODY, Ease, Emote, Key, MAX_ALL_KEYS, MAX_KEYS, MAX_LENGTH, MAX_MOVE, MAX_ROOT_MOVE,
    MAX_ROOT_TURN, MAX_TRACKS, MAX_TURN, Playing, Sample, Target, Track,
};
pub use fx::{
    Aura, Companion, From, HEAD, HEAD_CLEARANCE, MAX_AURA_RADIUS, MAX_COMPANION_ANCHOR,
    MAX_COMPANION_REACH, MAX_LAG, MAX_PARTICLE_SIZE, MAX_SPRITE, MAX_TRAIL_LIFETIME,
    MAX_TRAIL_RATE, MAX_TRAIL_SPRITES, Trail,
};
pub use item::{
    Animation, Axis, Bone, Error, FORMAT, Face, Item, MAX_MARK, MAX_PARTS, MAX_REACH, MAX_TEXTURE,
    MAX_VERTICES, Motion, Part, Slot, Tag, Texture,
};
pub use local::Local;
pub use pose::{Pose, pose_matrix};

/// Cosmetics run by default; `HORIZON_COSMETICS=0` or `TORCH_COSMETICS=0` turns
/// them off for one run.
pub fn enabled() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        match (
            std::env::var("TORCH_COSMETICS").as_deref(),
            std::env::var("HORIZON_COSMETICS").as_deref(),
        ) {
            (Ok("0"), _) | (_, Ok("0")) => false,
            (Ok("1"), _) | (_, Ok("1")) => true,
            _ => true,
        }
    })
}

/// The folder local items are read from: `TORCH_COSMETICS_LOCAL`, falling back
/// to Horizon's `HORIZON_COSMETICS_LOCAL`.
pub fn local_dir() -> Option<std::path::PathBuf> {
    std::env::var_os("TORCH_COSMETICS_LOCAL")
        .or_else(|| std::env::var_os("HORIZON_COSMETICS_LOCAL"))
        .filter(|v| !v.is_empty())
        .map(std::path::PathBuf::from)
}