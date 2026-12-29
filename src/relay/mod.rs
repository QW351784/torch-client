//! Play with friends relay and wire protocol pieces ported from Horizon `crates/horizon-friends`
//! and `crates/horizon-relay`: invite codes, the line protocol, the per-address limiter and the
//! relay server itself (registration, guest matching, attach authentication, byte forwarding,
//! `/health` and `/whoami`). Torch has no launcher or game integration that opens or joins a
//! relayed world yet.
pub mod code;
pub mod limits;
#[cfg(not(target_arch = "wasm32"))]
pub mod server;
pub mod wire;

#[cfg(not(target_arch = "wasm32"))]
use std::{
    io,
    net::{Shutdown, TcpStream},
    sync::mpsc::{RecvTimeoutError, Sender, channel},
    time::Duration,
};

/// Ends a stream's opening once its time is up; dropping it first lets the stream go on. A read
/// timeout alone restarts with every byte, so a peer sending one byte at a time could hold a
/// handshake (and its slot) for hours. From Horizon `horizon-friends/src/lib.rs`.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) struct Deadline {
    _cancel: Sender<()>,
}

/// Shut `stream` down after `limit` unless the returned [`Deadline`] is dropped before.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn deadline(stream: &TcpStream, limit: Duration) -> io::Result<Deadline> {
    crate::relay_deadline(stream, limit)
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn relay_deadline(stream: &TcpStream, limit: Duration) -> io::Result<Deadline> {
    let stream = stream.try_clone()?;
    let (tx, rx) = channel::<()>();
    std::thread::Builder::new()
        .name("torch-relay-deadline".into())
        .spawn(move || {
            if rx.recv_timeout(limit) == Err(RecvTimeoutError::Timeout) {
                let _ = stream.shutdown(Shutdown::Both);
            }
        })?;
    Ok(Deadline { _cancel: tx })
}

/// TCP keepalive for relayed connections (10 s idle, 3 s interval, 3 probes where supported),
/// from Horizon `horizon-friends/src/lib.rs`.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn set_tcp_keepalive(stream: &TcpStream) -> io::Result<()> {
    let sock = socket2::SockRef::from(stream);
    let keepalive = socket2::TcpKeepalive::new()
        .with_time(Duration::from_secs(10))
        .with_interval(Duration::from_secs(3));
    #[cfg(not(any(target_os = "windows", target_os = "openbsd")))]
    let keepalive = keepalive.with_retries(3);
    sock.set_tcp_keepalive(&keepalive)
}
