//! Play with Friends on the joining side: `friend:` addresses read as invite codes and are
//! joined through this crate's tunnel. Ported from Horizon `crates/horizon-friends/src/game.rs`
//! without the `horizon-platform` hook trait; Torch can call [`Friends`] from its address layer.
use crate::friends::{
    PathMode,
    guest::{self, GuestConfig},
    invite::{Parsed, parse},
    relay_url,
};
use std::net::SocketAddr;

/// What a Torch launcher/address layer can register: Play with Friends' resolver.
pub static HOOKS: Friends = Friends;

/// Progress a caller can show while [`Friends::open`] connects.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Progress {
    Finding,
    Connected { direct: bool },
}

/// A joined tunnel listening on the local machine. Pass `token` to the game's handshake.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Opened {
    pub port: u16,
    pub token: Vec<u8>,
}

pub struct Friends;

impl Friends {
    /// Whether `code` is an invite code. A short code needs Join a Friend (`full == false`), as
    /// it could otherwise be a host name in Direct Connection.
    pub fn is_code(&self, code: &str, full: bool) -> bool {
        match parse(code) {
            Some(Parsed::Long(_)) => true,
            Some(Parsed::Short(_)) => !full,
            None => false,
        }
    }

    /// The nameplate to show beside a short code; a full invite hides everything.
    pub fn nameplate(&self, code: &str) -> Option<String> {
        match parse(code) {
            Some(Parsed::Short(c)) => Some(c.nameplate),
            _ => None,
        }
    }

    /// The part of an invite safe to show other hosts: endpoints and the relay's nameplate,
    /// never the invite's or relay code's secret.
    pub fn public_part(&self, code: &str) -> String {
        match parse(code) {
            Some(Parsed::Short(code)) => code.nameplate,
            Some(Parsed::Long(invite)) => {
                let relay = invite
                    .relay
                    .map(|r| format!("{}/{}", r.address, r.code.nameplate));
                let endpoints = invite.endpoints.iter().map(SocketAddr::to_string);
                endpoints.chain(relay).collect::<Vec<_>>().join(",")
            }
            None => String::new(),
        }
    }

    pub fn relay_from_env(&self) -> Option<String> {
        relay_url()
    }

    /// Join the friend world behind `code` through `relay` (or the environment's relay) and open
    /// a loopback tunnel for the game.
    pub fn open(
        &self,
        code: &str,
        relay: Option<String>,
        protocol: i32,
        game: String,
        progress: &mut dyn FnMut(Progress),
    ) -> Result<Opened, String> {
        progress(Progress::Finding);
        let tunnel = guest::join(&GuestConfig {
            code: code.to_owned(),
            relay,
            protocol,
            game,
            path: PathMode::from_env(),
        })
        .map_err(|e| e.to_string())?;
        progress(Progress::Connected {
            direct: tunnel.direct,
        });
        let loopback = tunnel.serve_loopback().map_err(|e| e.to_string())?;
        Ok(Opened {
            port: loopback.port,
            token: loopback.token.to_vec(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{Friends, HOOKS};
    use crate::friends::{
        ADDRESS_PREFIX,
        invite::{self, Invite},
    };

    fn short(nameplate: &str, secret: &str) -> crate::relay::code::Code {
        crate::relay::code::Code {
            nameplate: nameplate.into(),
            secret: secret.into(),
        }
    }

    #[test]
    fn invites_are_read_and_their_secret_never_shown() {
        let invite = Invite {
            secret: *b"0123456789",
            port: 25580,
            endpoints: vec!["192.168.1.20:25580".parse().unwrap()],
            relay: None,
        }
        .encode();
        assert!(HOOKS.is_code(&invite, true));
        let short = short("K7QM", "3XPD").to_string();
        assert!(HOOKS.is_code(&short, false));
        assert!(!HOOKS.is_code(&short, true));
        for host in ["localhost", "example.org:25566", "abcdefgh", "[::1]:25568"] {
            assert!(!HOOKS.is_code(host, true), "{host}");
        }
        assert_eq!(HOOKS.nameplate(&invite), None);
        assert_eq!(HOOKS.nameplate(&short).as_deref(), Some("K7QM"));
        assert!(ADDRESS_PREFIX.ends_with(':'));
    }

    #[test]
    fn friends_worlds_are_told_apart_by_their_hosts_never_by_their_secrets() {
        const PORT: u16 = 50000;
        const RELAY: &str = "relay.example.com:443";
        let friends = Friends;
        let invite = |secret: u8, host: &str, relay: Option<crate::relay::code::Code>| {
            let code = Invite {
                secret: [secret; invite::SECRET],
                port: PORT,
                endpoints: vec![format!("{host}:{PORT}").parse().unwrap()],
                relay: relay.map(|code| invite::RelayRef {
                    address: RELAY.into(),
                    code,
                }),
            }
            .encode();
            friends.public_part(&code)
        };
        assert_ne!(
            invite(1, "192.168.1.5", None),
            invite(1, "192.168.1.6", None),
            "two friends"
        );
        assert_ne!(
            invite(1, "192.168.1.5", Some(short("ABCD", "WXYZ"))),
            invite(1, "192.168.1.5", Some(short("EFGH", "WXYZ"))),
            "two friends on other networks behind the same private address"
        );
        assert_eq!(
            invite(1, "192.168.1.5", Some(short("ABCD", "WXYZ"))),
            invite(2, "192.168.1.5", Some(short("ABCD", "QRST"))),
            "the invite's and the relay code's secrets take no part"
        );
        let typed = |code: crate::relay::code::Code| friends.public_part(&code.to_string());
        assert_eq!(typed(short("ABCD", "WXYZ")), typed(short("ABCD", "QRST")));
        assert_eq!(typed(short("ABCD", "WXYZ")), "ABCD");
    }
}
