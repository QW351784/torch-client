//! Play with Friends client foundations, ported from Horizon `crates/horizon-friends`:
//! invite codes (direct endpoints plus an optional relay), STUN public-address discovery and the
//! end-to-end encrypted tunnel used between host and guest. Torch has no launcher/game
//! integration that opens the direct port or joins a friend world yet.
#[cfg(not(target_arch = "wasm32"))]
pub mod crypto;
#[cfg(not(target_arch = "wasm32"))]
pub mod direct;
#[cfg(not(target_arch = "wasm32"))]
pub mod game;
#[cfg(not(target_arch = "wasm32"))]
pub mod guest;
#[cfg(not(target_arch = "wasm32"))]
pub mod host;
pub mod invite;
#[cfg(not(target_arch = "wasm32"))]
pub mod portmap;
#[cfg(not(target_arch = "wasm32"))]
pub mod reach;
#[cfg(not(target_arch = "wasm32"))]
pub mod session;
#[cfg(not(target_arch = "wasm32"))]
pub mod stun;

pub use crate::relay::code::Code;
#[cfg(not(target_arch = "wasm32"))]
pub use crate::relay::wire;
#[cfg(not(target_arch = "wasm32"))]
pub use guest::{JoinError, Tunnel};
#[cfg(not(target_arch = "wasm32"))]
pub use host::{Host, HostConfig, HostEvent, HostState};

#[cfg(not(target_arch = "wasm32"))]
use std::{
    io,
    net::{Shutdown, SocketAddr, TcpStream, ToSocketAddrs},
    sync::mpsc::{RecvTimeoutError, Sender, channel},
    thread::JoinHandle,
    time::Duration,
};

/// The game's server address for a friend's world: `friend:K7QM-3XPD` (`torch-client --server
/// friend:...`). Ported from Horizon `horizon-friends/src/lib.rs`.
pub const ADDRESS_PREFIX: &str = "friend:";

/// Fill `buf` from the OS random generator.
pub(crate) fn fill_random(buf: &mut [u8]) -> std::io::Result<()> {
    getrandom::fill(buf).map_err(|e| std::io::Error::other(e.to_string()))
}

/// Ends a stream's opening once its time is up; dropping it first lets the stream go on. A read
/// timeout alone restarts with every byte, so a peer sending one byte at a time could hold a
/// handshake (and its slot) for hours.
#[cfg(not(target_arch = "wasm32"))]
pub struct Deadline {
    _cancel: Sender<()>,
}

/// Shut `stream` down after `limit` unless the returned [`Deadline`] is dropped before.
#[cfg(not(target_arch = "wasm32"))]
pub fn deadline(stream: &TcpStream, limit: Duration) -> io::Result<Deadline> {
    let stream = stream.try_clone()?;
    let (tx, rx) = channel::<()>();
    std::thread::Builder::new()
        .name("torch-friends-deadline".into())
        .spawn(move || {
            if rx.recv_timeout(limit) == Err(RecvTimeoutError::Timeout) {
                let _ = stream.shutdown(Shutdown::Both);
            }
        })?;
    Ok(Deadline { _cancel: tx })
}

/// Which paths a session may take (`TORCH_FRIENDS_PATH`, with `HORIZON_FRIENDS_PATH` kept as
/// a compatibility fallback).
#[cfg(not(target_arch = "wasm32"))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PathMode {
    /// Direct when the ends reach each other, else the relay.
    Auto,
    /// Never connect directly: the other end doesn't learn this one's address.
    RelayOnly,
    /// Never fall back to the relay (tests).
    DirectOnly,
}
#[cfg(not(target_arch = "wasm32"))]
impl PathMode {
    pub fn from_env() -> Self {
        match env_first("TORCH_FRIENDS_PATH", "HORIZON_FRIENDS_PATH").as_deref() {
            Some("relay") => Self::RelayOnly,
            Some("direct") => Self::DirectOnly,
            _ => Self::Auto,
        }
    }
}

/// A relay from `TORCH_RELAY_URL` (`HORIZON_RELAY_URL` kept as a fallback; tests, or players who
/// set it in the environment); the game adds its own setting. None by default: friends join from
/// the code alone.
#[cfg(not(target_arch = "wasm32"))]
pub fn relay_url() -> Option<String> {
    env_first("TORCH_RELAY_URL", "HORIZON_RELAY_URL")
}

/// The first set, non-empty environment variable among `names`.
#[cfg(not(target_arch = "wasm32"))]
fn env_first(primary: &str, fallback: &str) -> Option<String> {
    [primary, fallback]
        .into_iter()
        .find_map(|name| std::env::var(name).ok())
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
}

/// `host:port`, optionally written `tcp://host:port`.
#[cfg(not(target_arch = "wasm32"))]
pub fn resolve_relay(url: &str) -> io::Result<Vec<SocketAddr>> {
    let address = url
        .trim()
        .trim_start_matches("tcp://")
        .trim_end_matches('/');
    let found: Vec<SocketAddr> = address.to_socket_addrs()?.collect();
    if found.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "the relay's name didn't resolve",
        ));
    }
    Ok(found)
}

/// Configure TCP keepalive probes so dead peers (lost Wi-Fi, sleep, or silent NAT teardown) are
/// detected by the OS instead of holding threads indefinitely.
#[cfg(not(target_arch = "wasm32"))]
pub fn set_tcp_keepalive(stream: &TcpStream) -> io::Result<()> {
    let sock = socket2::SockRef::from(stream);
    let keepalive = socket2::TcpKeepalive::new()
        .with_time(Duration::from_secs(10))
        .with_interval(Duration::from_secs(3));
    #[cfg(not(any(target_os = "windows", target_os = "openbsd")))]
    let keepalive = keepalive.with_retries(3);
    sock.set_tcp_keepalive(&keepalive)
}

/// Carry one connection both ways between a plain stream (the game's) and a protected one, until
/// either side ends; then both are closed.
#[cfg(not(target_arch = "wasm32"))]
pub fn pump(
    plain: TcpStream,
    mut reader: crypto::SecureReader<TcpStream>,
    mut writer: crypto::SecureWriter<TcpStream>,
) -> io::Result<JoinHandle<()>> {
    use io::{Read, Write};
    for s in [&plain, reader.get_ref(), writer.get_ref()] {
        s.set_read_timeout(None)?;
        let _ = s.set_nodelay(true);
        let _ = set_tcp_keepalive(s);
    }
    let mut plain_in = plain.try_clone()?;
    let mut plain_out = plain;
    let outbound = std::thread::Builder::new()
        .name("torch-friends-out".into())
        .spawn(move || {
            let mut buf = [0u8; crypto::MAX_PAYLOAD];
            loop {
                match plain_in.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        if writer.write_data(&buf[..n]).is_err() {
                            break;
                        }
                    }
                }
            }
            let _ = writer.get_ref().shutdown(std::net::Shutdown::Both);
            let _ = plain_in.shutdown(std::net::Shutdown::Both);
        })?;
    std::thread::Builder::new()
        .name("torch-friends-in".into())
        .spawn(move || {
            while let Ok(Some(frame)) = reader.read_frame() {
                if let crypto::Frame::Data(d) = frame
                    && plain_out.write_all(&d).is_err()
                {
                    break;
                }
            }
            let _ = plain_out.shutdown(std::net::Shutdown::Both);
            let _ = reader.get_ref().shutdown(std::net::Shutdown::Both);
            let _ = outbound.join();
        })
}
