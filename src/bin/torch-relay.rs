//! `torch-relay`: the Play with Friends relay server entry point, ported from Horizon
//! `crates/horizon-relay/src/main.rs` (LGPL-3.0-or-later). Listens on `$PORT` (7000 when unset;
//! `RELAY_BIND` for one address) and reads its limits from the `RELAY_*` variables. Prints counts
//! every five minutes, nothing else. Only builds on non-wasm targets, like the relay server core.
use std::{net::TcpListener, time::Duration};
use torch_client::relay::server::{Config, Relay};

fn main() {
    let port: u16 = std::env::var("PORT")
        .ok()
        .and_then(|p| p.trim().parse().ok())
        .unwrap_or(7000);
    // RELAY_BIND picks one address (e.g. only a tailnet); else dual-stack
    // where the system allows it, else IPv4.
    let bind = std::env::var("RELAY_BIND")
        .ok()
        .filter(|b| !b.trim().is_empty());
    let listener = match bind {
        Some(address) => TcpListener::bind((address.trim(), port)),
        None => TcpListener::bind(("::", port)).or_else(|_| TcpListener::bind(("0.0.0.0", port))),
    }
    .unwrap_or_else(|e| {
        eprintln!("torch-relay: can't listen on port {port}: {e}");
        std::process::exit(1);
    });
    let config = Config::from_env().unwrap_or_else(|e| {
        eprintln!("torch-relay: {e}");
        std::process::exit(1);
    });
    println!(
        "torch-relay {} listening on port {port} (hosts {}, bridges {}, {} KiB/s per stream, per-address limits {})",
        env!("CARGO_PKG_VERSION"),
        config.max_hosts,
        config.max_bridges,
        (config.session_rate / 1024.0) as u64,
        if config.per_address { "on" } else { "off" },
    );
    let relay = Relay::new(config);
    let r = relay.clone();
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(Duration::from_secs(300));
            println!("{}", r.counts().json());
        }
    });
    relay.serve(listener);
}
