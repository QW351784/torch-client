//! PvP HUD information widgets ported from Horizon's `pvp_hud.rs` / `entities/pvp.rs`
//! (LGPL-3.0-or-later, Horizon Team): clock, ping, speed and server address.

use crate::gui::Snapshot;
use crate::gui::painter::Painter;
use crate::modules::hud_panels::TextPanel;
use crate::modules::registry::extra_hud as setting;
use crate::modules::store;

pub const CLOCK_W: f32 = 34.0;
pub const PING_W: f32 = 80.0;
pub const SPEED_W: f32 = 88.0;
pub const SERVER_W: f32 = 128.0;
pub const WIDGET_H: f32 = TextPanel::height(1, 0);

const TEXT_RGB: u32 = 0xFFFF_FFFF;

/// Local mean time of day as `HH:MM`.
pub fn clock_text(local_secs: i64) -> String {
    let day = local_secs.rem_euclid(86_400);
    format!("{:02}:{:02}", day / 3_600, (day % 3_600) / 60)
}

/// Horizontal speed in tenths of a block per second, sampled at most every 0.25 s.
/// Based on Horizon's `pvp_hud::Speed`; teleports (over 200 blocks/s) read as zero.
#[derive(Clone, Copy, Debug, Default)]
pub struct SpeedTracker {
    last: Option<([f64; 2], f64)>,
    tenths: u32,
}

impl SpeedTracker {
    pub const SAMPLE: f64 = 0.25;

    pub const fn new() -> Self {
        SpeedTracker {
            last: None,
            tenths: 0,
        }
    }

    pub fn reset(&mut self) {
        *self = Self::new();
    }

    pub fn sample(&mut self, x: f64, z: f64, now: f64) -> u32 {
        match self.last {
            Some((_, at)) if now - at < Self::SAMPLE => {}
            Some(([lx, lz], at)) => {
                let d = ((x - lx).powi(2) + (z - lz).powi(2)).sqrt();
                let v = d / (now - at);
                self.tenths = if v > 200.0 {
                    0
                } else {
                    (v * 10.0).round() as u32
                };
                self.last = Some(([x, z], now));
            }
            None => self.last = Some(([x, z], now)),
        }
        self.tenths
    }
}

pub fn format_tenths(n: u32) -> String {
    format!("{}.{}", n / 10, n % 10)
}

pub fn draw_clock(p: &mut Painter, _snap: &Snapshot) {
    if !store().flag(setting::CLOCK) {
        return;
    }
    let secs = crate::platform::time::unix_time().as_secs() as i64;
    let local = crate::platform::time::local_secs(secs);
    let mut panel = TextPanel::new(p, CLOCK_W);
    panel.text(&clock_text(local), TEXT_RGB);
}

pub fn draw_ping(p: &mut Painter, snap: &Snapshot) {
    if !store().flag(setting::PING) {
        return;
    }
    let Some(ms) = snap.latency.filter(|&ms| ms > 0) else {
        return;
    };
    let mut panel = TextPanel::new(p, PING_W);
    panel.text(&crate::lang::trf!("modmsg.hud_widget.ping", ms), TEXT_RGB);
}

pub fn draw_speed(p: &mut Painter, snap: &Snapshot) {
    static SPEED: std::sync::Mutex<SpeedTracker> = std::sync::Mutex::new(SpeedTracker::new());
    if !store().flag(setting::SPEED) {
        SPEED.lock().unwrap_or_else(|e| e.into_inner()).reset();
        return;
    }
    let now = crate::platform::time::epoch().elapsed().as_secs_f64();
    let tenths = SPEED.lock().unwrap_or_else(|e| e.into_inner()).sample(
        snap.feet_pos[0],
        snap.feet_pos[2],
        now,
    );
    let mut panel = TextPanel::new(p, SPEED_W);
    panel.text(
        &crate::lang::trf!("modmsg.hud_widget.speed", format_tenths(tenths)),
        TEXT_RGB,
    );
}

pub fn draw_server(p: &mut Painter, snap: &Snapshot) {
    if !store().flag(setting::SERVER) {
        return;
    }
    let Some(address) = snap.server_address.as_deref() else {
        return;
    };
    let mut panel = TextPanel::new(p, SERVER_W);
    panel.text(
        &crate::lang::trf!("modmsg.hud_widget.server", address),
        TEXT_RGB,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hud_info_clock_formats_two_digits() {
        assert_eq!(clock_text(14 * 3600 + 5 * 60), "14:05");
        assert_eq!(clock_text(9 * 3600 + 59 * 60 + 59), "09:59");
        assert_eq!(clock_text(86_400 + 25 * 3600 + 7 * 60), "01:07");
    }

    #[test]
    fn hud_info_speed_samples_every_quarter_second() {
        let mut s = SpeedTracker::new();
        assert_eq!(s.sample(0.0, 0.0, 10.0), 0);
        // Too soon: keeps the previous reading and does not move the sample point.
        assert_eq!(s.sample(0.1, 0.0, 10.1), 0);
        // One block in 0.25 s = 4 blocks/s.
        assert_eq!(s.sample(1.0, 0.0, 10.25), 40);
        assert_eq!(format_tenths(40), "4.0");
        assert_eq!(format_tenths(43), "4.3");
    }

    #[test]
    fn hud_info_speed_ignores_teleports() {
        let mut s = SpeedTracker::new();
        s.sample(0.0, 0.0, 0.0);
        s.sample(1.0, 0.0, 0.25);
        assert_eq!(s.sample(1000.0, 0.0, 0.5), 0);
        // Back to a normal pace after the teleport.
        assert_eq!(s.sample(1000.5, 0.0, 0.75), 20);
    }

    #[test]
    fn hud_info_speed_reset_forgets_last_point() {
        let mut s = SpeedTracker::new();
        s.sample(0.0, 0.0, 0.0);
        assert_eq!(s.sample(1.0, 0.0, 0.25), 40);
        s.reset();
        assert_eq!(s.sample(100.0, 0.0, 0.5), 0);
    }
}
