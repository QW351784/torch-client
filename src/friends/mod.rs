//! Play with Friends client foundations, ported from Horizon `crates/horizon-friends`:
//! invite codes (direct endpoints plus an optional relay), STUN public-address discovery and the
//! end-to-end encrypted tunnel used between host and guest. Torch has no launcher/game
//! integration that opens the direct port or joins a friend world yet.
#[cfg(not(target_arch = "wasm32"))]
pub mod crypto;
#[cfg(not(target_arch = "wasm32"))]
pub mod direct;
pub mod invite;
#[cfg(not(target_arch = "wasm32"))]
pub mod portmap;
#[cfg(not(target_arch = "wasm32"))]
pub mod reach;
#[cfg(not(target_arch = "wasm32"))]
pub mod stun;

/// Fill `buf` from the OS random generator.
pub(crate) fn fill_random(buf: &mut [u8]) -> std::io::Result<()> {
    getrandom::fill(buf).map_err(|e| std::io::Error::other(e.to_string()))
}
