//! Auto-reconnect for lost multiplayer connections.
//!
//! Behavior and policy adapted from Horizon's auto-reconnect extra
//! (`crates/horizon-client/src/reconnect.rs`, LGPL-3.0-or-later).
//! Only lost connections and retryable server shutdowns/timeouts are retried;
//! kicks, bans, whitelist/version refusals and account problems never are.
use crate::platform::time::Instant;
use std::time::Duration;

/// Seconds before each attempt; there are no more after the last.
pub(crate) const DELAYS: [u64; 5] = [5, 10, 20, 40, 60];
/// Staying connected this long counts the next drop as a fresh one.
pub(crate) const STABLE: Duration = Duration::from_secs(60);

/// Whether a disconnect may be retried.
///
/// `from_server` is true when the server (or a permanent refusal) supplied
/// `reason`, rather than the connection itself failing.
pub(crate) fn allowed(reason: &str, key: Option<&str>, from_server: bool) -> bool {
    if let Some(decision) = key.and_then(classified_key) {
        return decision;
    }
    let r = reason.to_lowercase();
    const NEVER: [&str; 14] = [
        "banned",
        "kick",
        "white-list",
        "whitelist",
        "incompatible",
        "outdated",
        "another location",
        "online mode",
        "invalid server address",
        "invalid session",
        "multiplayer is disabled",
        "failed to verify username",
        "microsoft",
        "authentication",
    ];
    if NEVER.iter().any(|w| r.contains(w)) {
        return false;
    }
    if !from_server {
        // Only retry connection-level failures, never login/profile errors.
        if r.is_empty() {
            return true;
        }
        const RETRY_CONNECTION: [&str; 13] = [
            "connection lost",
            "connection failed",
            "could not connect",
            "failed to connect",
            "timed out",
            "timeout",
            "connection reset",
            "broken pipe",
            "unexpected eof",
            "connection refused",
            "network is unreachable",
            "network unreachable",
            "server closed",
        ];
        return RETRY_CONNECTION.iter().any(|w| r.contains(w));
    }
    // The server going away for a while: vanilla's shutdown and time-out
    // reasons, a full server, a slow login, and the server's session servers
    // being down.
    const RETRY: [&str; 6] = [
        "server closed",
        "timed out",
        "the server is full",
        "took too long to log in",
        "authentication servers",
        "restart",
    ];
    RETRY.iter().any(|w| r.contains(w))
}

/// The key-based counterpart: `Some` when the translation key alone decides.
fn classified_key(key: &str) -> Option<bool> {
    const NEVER: [&str; 15] = [
        "multiplayer.disconnect.banned",
        "multiplayer.disconnect.ip_banned",
        "multiplayer.disconnect.kicked",
        "multiplayer.disconnect.not_whitelisted",
        "multiplayer.disconnect.incompatible",
        "multiplayer.disconnect.outdated_client",
        "multiplayer.disconnect.outdated_server",
        "multiplayer.disconnect.duplicate_login",
        "multiplayer.disconnect.unverified_username",
        "disconnect.loginFailedInfo.invalidSession",
        "disconnect.loginFailedInfo.insufficientPrivileges",
        "disconnect.loginFailedInfo.userBanned",
        "multiplayer.disconnect.chat_validation_failed",
        "multiplayer.disconnect.too_many_pending_chats",
        "multiplayer.disconnect.illegal_characters",
    ];
    const RETRY: [&str; 6] = [
        "multiplayer.disconnect.server_shutdown",
        "multiplayer.disconnect.server_full",
        "multiplayer.disconnect.slow_login",
        "multiplayer.disconnect.authservers_down",
        "disconnect.loginFailedInfo.serversUnavailable",
        "disconnect.timeout",
    ];
    (key == "disconnect.loginFailedInfo" || NEVER.iter().any(|k| key.starts_with(k)))
        .then_some(false)
        .or_else(|| RETRY.iter().any(|k| key.starts_with(k)).then_some(true))
}

/// A planned reconnect attempt.
#[derive(Clone, Debug)]
pub(crate) struct Pending {
    at: Instant,
    pub(crate) attempt: usize,
}

impl Pending {
    /// Whole seconds left, rounded up.
    pub(crate) fn seconds_left(&self, now: Instant) -> u64 {
        let left = self.at.saturating_duration_since(now);
        left.as_secs() + u64::from(left.subsec_nanos() > 0)
    }

    pub(crate) fn due(&self, now: Instant) -> bool {
        now >= self.at
    }
}

/// Per-client reconnect state.
#[derive(Debug, Default)]
pub(crate) struct State {
    address: Option<String>,
    attempts: usize,
    joined: Option<Instant>,
    pending: Option<Pending>,
}

impl State {
    /// A connection to `address` starts. A new address starts counting anew.
    pub(crate) fn connecting(&mut self, address: &str, _now: Instant) {
        self.set_address(address);
        self.joined = None;
        self.pending = None;
    }

    /// Keep the address in sync with the session (for example after a transfer).
    pub(crate) fn set_address(&mut self, address: &str) {
        if self.address.as_deref() != Some(address) {
            self.address = Some(address.to_owned());
            self.attempts = 0;
            self.pending = None;
        }
    }

    /// The server let the player in.
    pub(crate) fn joined(&mut self, now: Instant) {
        if self.joined.is_none() {
            self.joined = Some(now);
        }
    }

    /// The player left on purpose, or cancelled: forget everything.
    pub(crate) fn reset(&mut self) {
        *self = Self::default();
    }

    /// The connection ended: schedule the next attempt, or give up.
    pub(crate) fn ended(
        &mut self,
        reason: &str,
        key: Option<&str>,
        from_server: bool,
        now: Instant,
    ) -> Option<Pending> {
        if self
            .joined
            .take()
            .is_some_and(|t| now.saturating_duration_since(t) >= STABLE)
        {
            self.attempts = 0;
        }
        if self.address.is_none() {
            self.pending = None;
            return None;
        }
        if !allowed(reason, key, from_server) || self.attempts >= DELAYS.len() {
            self.reset();
            return None;
        }
        let delay = Duration::from_secs(DELAYS[self.attempts]);
        self.attempts += 1;
        let pending = Pending {
            at: now + delay,
            attempt: self.attempts,
        };
        self.pending = Some(pending.clone());
        Some(pending)
    }

    /// If a retry is due, consume it and return the address to reconnect to.
    pub(crate) fn due_address(&mut self, now: Instant) -> Option<String> {
        let pending = self.pending.as_ref()?;
        if !pending.due(now) {
            return None;
        }
        self.pending = None;
        self.address.clone()
    }

    /// Text for the disconnected screen while a retry is counting down.
    pub(crate) fn status_text(&self, now: Instant) -> Option<String> {
        let pending = self.pending.as_ref()?;
        // en: Reconnecting in %s s (attempt %s of %s)
        Some(crate::lang::trf!(
            "gui.disconnected.reconnecting",
            pending.seconds_left(now),
            pending.attempt,
            DELAYS.len()
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lost_connections_and_retryable_server_reasons_are_retried() {
        assert!(allowed("Connection lost", None, false));
        assert!(allowed("Connection failed: timed out", None, false));
        assert!(allowed("", None, false));
        assert!(allowed(
            "",
            Some("multiplayer.disconnect.server_shutdown"),
            true
        ));
        assert!(allowed(
            "",
            Some("disconnect.loginFailedInfo.serversUnavailable"),
            true
        ));
        assert!(allowed(
            "Server closed",
            Some("multiplayer.disconnect.server_shutdown"),
            true
        ));
    }

    #[test]
    fn kicks_bans_and_account_problems_are_never_retried() {
        assert!(!allowed("Kicked by an operator", None, true));
        assert!(!allowed("Banned from this server", None, true));
        assert!(!allowed("Outdated client", None, true));
        assert!(!allowed("", Some("multiplayer.disconnect.kicked"), true));
        assert!(!allowed("", Some("multiplayer.disconnect.banned"), true));
        assert!(!allowed("", Some("disconnect.loginFailedInfo"), true));
        assert!(!allowed(
            "Could not reach Microsoft: network error",
            None,
            false
        ));
        assert!(!allowed("Authentication failed", None, false));
        assert!(!allowed("Unknown host", None, false));
    }

    #[test]
    fn retries_back_off_and_stop_after_five_attempts() {
        let now = Instant::now();
        let mut state = State::default();
        state.connecting("play.example.com", now);
        for (i, delay) in DELAYS.iter().enumerate() {
            let pending = state
                .ended("Connection lost", None, false, now)
                .expect("a retry should be scheduled");
            assert_eq!(pending.attempt, i + 1);
            assert!(
                state
                    .due_address(now + Duration::from_secs(*delay - 1))
                    .is_none()
            );
            assert_eq!(
                state
                    .due_address(now + Duration::from_secs(*delay))
                    .as_deref(),
                Some("play.example.com")
            );
        }
        assert!(state.ended("Connection lost", None, false, now).is_none());
        assert!(state.address.is_none());
    }

    #[test]
    fn staying_connected_for_a_minute_resets_the_attempts() {
        let now = Instant::now();
        let mut state = State::default();
        state.connecting("play.example.com", now);
        assert!(state.ended("Connection lost", None, false, now).is_some());
        state.connecting("play.example.com", now);
        state.joined(now);
        let later = now + STABLE;
        let pending = state
            .ended("Connection lost", None, false, later)
            .expect("a fresh retry should be scheduled");
        assert_eq!(pending.attempt, 1);
    }

    #[test]
    fn a_new_address_starts_the_attempt_count_again() {
        let now = Instant::now();
        let mut state = State::default();
        state.connecting("a.example.com", now);
        assert!(state.ended("Connection lost", None, false, now).is_some());
        state.connecting("b.example.com", now);
        let pending = state
            .ended("Connection lost", None, false, now)
            .expect("a retry should be scheduled");
        assert_eq!(pending.attempt, 1);
        assert_eq!(
            state
                .due_address(now + Duration::from_secs(DELAYS[0]))
                .as_deref(),
            Some("b.example.com")
        );
    }

    #[test]
    fn status_text_shows_countdown_and_attempt() {
        let now = Instant::now();
        let mut state = State::default();
        state.connecting("play.example.com", now);
        state.ended("Connection lost", None, false, now);
        let text = state.status_text(now).unwrap();
        assert!(text.contains("5"));
        assert!(text.contains("1"));
    }
}
