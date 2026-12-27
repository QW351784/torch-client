//! Play with friends relay pieces ported from Horizon `crates/horizon-friends` and
//! `crates/horizon-relay`: invite codes, the line protocol and the per-address request,
//! connection, host, bridge and unknown-code limiter.
pub mod code;
pub mod limits;
pub mod wire;
