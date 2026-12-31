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

pub fn background_alpha(percent: u32) -> u32 {
    (percent.min(100) * 255 + 50) / 100
}

/// ARGB box colour for the widget background; `None` when widget backgrounds are off.
pub fn hud_background(enabled: bool, opacity: f32) -> Option<u32> {
    let percent = opacity.round().clamp(0.0, 100.0) as u32;
    enabled.then(|| background_alpha(percent) << 24)
}

#[derive(Clone, Copy)]
pub struct HudStyle {
    pub background: Option<u32>,
    pub text: u32,
    pub shadow: bool,
}

/// The Horizon PvP HUD widget style: background box, opacity, text colour and shadow.
pub fn hud_style() -> HudStyle {
    let s = store();
    HudStyle {
        background: hud_background(
            s.flag(setting::HUD_BACKGROUND),
            s.num(setting::HUD_OPACITY),
        ),
        text: s.choice(setting::HUD_TEXT_COLOUR).argb(),
        shadow: s.flag(setting::HUD_SHADOW),
    }
}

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
    let style = hud_style();
    let mut panel = TextPanel::styled(p, CLOCK_W, style.background, style.shadow);
    panel.text(&clock_text(local), style.text);
}

pub fn draw_ping(p: &mut Painter, snap: &Snapshot) {
    if !store().flag(setting::PING) {
        return;
    }
    let Some(ms) = snap.latency.filter(|&ms| ms > 0) else {
        return;
    };
    let style = hud_style();
    let mut panel = TextPanel::styled(p, PING_W, style.background, style.shadow);
    // en: Ping: %s ms
    panel.text(&crate::lang::trf!("modmsg.hud_widget.ping", ms), style.text);
}

static SPEED: std::sync::Mutex<SpeedTracker> = std::sync::Mutex::new(SpeedTracker::new());

/// A server teleport moved the player; drop the old sample so the next reading is zero.
pub fn note_teleport() {
    if super::enabled() && store().flag(setting::SPEED) {
        SPEED.lock().unwrap_or_else(|e| e.into_inner()).reset();
    }
}

pub fn draw_speed(p: &mut Painter, snap: &Snapshot) {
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
    let style = hud_style();
    let mut panel = TextPanel::styled(p, SPEED_W, style.background, style.shadow);
    panel.text(
        // en: Speed: %s b/s
        &crate::lang::trf!("modmsg.hud_widget.speed", format_tenths(tenths)),
        style.text,
    );
}

pub fn draw_server(p: &mut Painter, snap: &Snapshot) {
    if !store().flag(setting::SERVER) {
        return;
    }
    let Some(address) = snap.server_address.as_deref() else {
        return;
    };
    let style = hud_style();
    let mut panel = TextPanel::styled(p, SERVER_W, style.background, style.shadow);
    panel.text(
        // en: %s
        &crate::lang::trf!("modmsg.hud_widget.server", address),
        style.text,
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

/// Which stack the held-item count icon shows and how many matching items the player carries.
#[derive(Clone, Debug)]
pub struct HeldCount {
    pub stack: crate::session::SlotStack,
    pub total: u32,
}

/// Counts the held item across the main inventory, hotbar and off hand. Bows and crossbows
/// count arrows instead. Shown only when there are at least two, or when holding a bow/crossbow
/// (matching Horizon's `held_count`).
pub fn held_count(
    hotbar: &[crate::session::SlotStack],
    menu: &[crate::session::SlotStack],
    selected: usize,
) -> Option<HeldCount> {
    let held = hotbar.get(selected)?;
    if held.is_empty() || held.modded.is_some() {
        return None;
    }
    let ranged = matches!(held.item, "bow" | "crossbow");
    let counts = |st: &crate::session::SlotStack| {
        !st.is_empty()
            && st.modded.is_none()
            && if ranged {
                matches!(st.item, "arrow" | "spectral_arrow" | "tipped_arrow")
            } else {
                st.item == held.item
            }
    };
    let slots: &[crate::session::SlotStack] = menu.get(9..).unwrap_or(hotbar);
    let mut first: Option<&crate::session::SlotStack> = None;
    let mut total = 0u32;
    for st in slots.iter().filter(|st| counts(st)) {
        if first.is_none() {
            first = Some(st);
        }
        total = total.saturating_add(u32::from(st.count));
    }
    if total == 0 || (!ranged && total <= 1) {
        return None;
    }
    Some(HeldCount {
        stack: first?.clone(),
        total,
    })
}

/// One hit landed, in hundredths of a block and how long it stays shown.
#[derive(Clone, Copy, Debug, Default)]
pub struct ReachTracker {
    last: Option<(f64, f64)>,
}

impl ReachTracker {
    pub const SHOWN: f64 = 3.0;

    pub fn hit(&mut self, distance: f64, now: f64) {
        self.last = Some((distance, now));
    }

    pub fn hundredths(&self, now: f64) -> Option<u32> {
        let (d, at) = self.last?;
        (now - at <= Self::SHOWN).then(|| (d * 100.0).round() as u32)
    }
}

pub fn format_hundredths(n: u32) -> String {
    format!("{}.{:02}", n / 100, n % 100)
}

/// Confirmed hits in a row, from Horizon's `pvp_hud::Combo`.
#[derive(Clone, Copy, Debug, Default)]
pub struct ComboTracker {
    count: u32,
    target: Option<(i32, f64)>,
    last_hit: f64,
}

impl ComboTracker {
    pub const CONFIRM: f64 = 1.0;
    pub const EXPIRE: f64 = 3.0;

    pub fn attacked(&mut self, id: i32, now: f64) {
        self.target = Some((id, now));
    }

    pub fn hurt(&mut self, id: i32, by_me: Option<bool>, now: f64) {
        let confirmed = match by_me {
            Some(mine) => mine,
            None => self
                .target
                .is_some_and(|(t, at)| t == id && now - at <= Self::CONFIRM),
        };
        if confirmed {
            self.target = None;
            self.count += 1;
            self.last_hit = now;
        }
    }

    pub fn broken(&mut self) {
        self.count = 0;
        self.target = None;
    }

    pub fn count(&mut self, now: f64) -> u32 {
        if now - self.last_hit > Self::EXPIRE {
            self.count = 0;
        }
        self.count
    }
}

static REACH: std::sync::Mutex<ReachTracker> = std::sync::Mutex::new(ReachTracker { last: None });
static COMBO: std::sync::Mutex<ComboTracker> = std::sync::Mutex::new(ComboTracker {
    count: 0,
    target: None,
    last_hit: 0.0,
});

fn now_secs() -> f64 {
    crate::platform::time::epoch().elapsed().as_secs_f64()
}

pub fn note_reach(distance: f64) {
    REACH
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .hit(distance, now_secs());
}

pub fn note_attack(target_id: Option<i32>) {
    if let Some(id) = target_id {
        COMBO
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .attacked(id, now_secs());
    }
}

pub fn note_damage(entity_id: i32, own_id: i32, source_id: Option<i32>) {
    let mut combo = COMBO.lock().unwrap_or_else(|e| e.into_inner());
    if entity_id == own_id {
        combo.broken();
    } else {
        let by_me = source_id.map(|id| id == own_id);
        combo.hurt(entity_id, by_me, now_secs());
    }
}

pub fn reset_combat() {
    REACH.lock().unwrap_or_else(|e| e.into_inner()).last = None;
    let mut combo = COMBO.lock().unwrap_or_else(|e| e.into_inner());
    combo.count = 0;
    combo.target = None;
    combo.last_hit = 0.0;
}

pub const HELD_W: f32 = 44.0;
pub const HELD_H: f32 = 18.0;
pub const COMBO_W: f32 = 76.0;
pub const REACH_W: f32 = 76.0;
pub const EFFECTS_W: f32 = 148.0;
pub const FPS_W: f32 = 58.0;
pub const COORDS_W: f32 = 118.0;
pub const CPS_W: f32 = 70.0;

/// Block coordinates as F3/Horizon show them: the player's feet position, floored.
pub fn block_coords(pos: [f64; 3]) -> [i32; 3] {
    pos.map(|v| v.floor() as i32)
}

/// Horizontal facing for Torch's camera yaw, matching the built-in Direction HUD.
pub fn facing_from_camera_yaw(yaw: f32) -> &'static str {
    let idx = (yaw / 90.0 + 0.5).floor() as i32;
    match idx.rem_euclid(4) {
        0 => "north",
        1 => "west",
        2 => "south",
        _ => "east",
    }
}

pub fn fps_round(fps: f32) -> u32 {
    fps.max(0.0).round() as u32
}

/// Whether the text effect HUD replaces the vanilla effect icons.
/// Mirrors Horizon's `hud.effects`: only active when the module and panel toggle are on,
/// and only where the click-GUI panel list is built.
pub fn effects_enabled() -> bool {
    cfg!(feature = "click_gui") && {
        let s = store();
        s.enabled(crate::modules::registry::Id::ExtraHud) && s.flag(setting::EFFECTS)
    }
}

/// Active effect lines as `(name with level, time left)` in vanilla display order.
pub fn effect_lines(
    effects: &[crate::play::mob_effects::MobEffectInstance],
    tick_rate: f32,
) -> Vec<(String, String)> {
    use crate::play::mob_effects;
    mob_effects::sorted(effects)
        .into_iter()
        .map(|e| {
            (
                mob_effects::display_name(&e.id, e.amplifier),
                mob_effects::format_duration(e.duration, 1.0, tick_rate),
            )
        })
        .collect()
}

pub fn draw_fps(p: &mut Painter, snap: &Snapshot) {
    if !store().flag(setting::FPS) {
        return;
    }
    let style = hud_style();
    let mut panel = TextPanel::styled(p, FPS_W, style.background, style.shadow);
    panel.text(
        // en: FPS: %s
        &crate::lang::trf!("modmsg.hud_widget.fps", fps_round(snap.fps)),
        style.text,
    );
}

pub fn draw_coords(p: &mut Painter, snap: &Snapshot) {
    if !store().flag(setting::COORDS) || snap.reduced_debug_info {
        return;
    }
    let [x, y, z] = block_coords(snap.feet_pos);
    let face = facing_from_camera_yaw(snap.camera_yaw);
    let face_name = match face {
        // en: north
        "north" => crate::lang::tr!("modmsg.hud_widget.direction.north"),
        // en: south
        "south" => crate::lang::tr!("modmsg.hud_widget.direction.south"),
        // en: west
        "west" => crate::lang::tr!("modmsg.hud_widget.direction.west"),
        // en: east
        _ => crate::lang::tr!("modmsg.hud_widget.direction.east"),
    };
    let style = hud_style();
    let mut panel = TextPanel::styled(p, COORDS_W, style.background, style.shadow);
    panel.text(
        // en: XYZ: %s, %s, %s
        &crate::lang::trf!("modmsg.hud_widget.coords", x, y, z),
        style.text,
    );
    panel.text(
        // en: Facing: %s
        &crate::lang::trf!("modmsg.hud_widget.facing", face_name),
        style.text,
    );
}

pub fn draw_cps(p: &mut Painter, _snap: &Snapshot) {
    if !store().flag(setting::CPS) {
        return;
    }
    let (left, right) = crate::modules::keystrokes::click_rates();
    let style = hud_style();
    let mut panel = TextPanel::styled(p, CPS_W, style.background, style.shadow);
    panel.text(
        // en: CPS: %s | %s
        &crate::lang::trf!("modmsg.hud_widget.cps", left, right),
        style.text,
    );
}

pub fn draw_effects(p: &mut Painter, snap: &Snapshot) {
    if !effects_enabled() {
        return;
    }
    if crate::modules::no_render::config().has(crate::modules::no_render::Part::PotionIcons) {
        return;
    }
    let lines = effect_lines(&snap.active_effects, snap.tick_rate.0);
    if lines.is_empty() {
        return;
    }
    let style = hud_style();
    let mut panel = TextPanel::styled(p, EFFECTS_W, style.background, style.shadow);
    for (name, time) in lines {
        panel.detail(&name, &time, style.text, 0xFFA0_A0A0);
    }
}

pub fn draw_held(p: &mut Painter, snap: &Snapshot) {
    if !store().flag(setting::HELD) {
        return;
    }
    let Some(held) = snap.held_count.as_ref() else {
        return;
    };
    let style = hud_style();
    if let Some(background) = style.background {
        p.fill(0.0, 0.0, HELD_W, HELD_H, background);
    } else {
        // Still reserve the widget's bounds for the HUD layout/editor.
        p.fill(0.0, 0.0, HELD_W, HELD_H, 0);
    }
    p.stack_icon_as(&held.stack, 2.0, 1.0, held.stack.item_use());
    p.text_plain(
        &held.total.to_string(),
        20.0,
        5.0,
        style.text,
        style.shadow,
    );
}

pub fn draw_combo(p: &mut Painter, _snap: &Snapshot) {
    if !store().flag(setting::COMBO) {
        return;
    }
    let count = COMBO
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .count(now_secs());
    let style = hud_style();
    let mut panel = TextPanel::styled(p, COMBO_W, style.background, style.shadow);
    panel.text(
        // en: Combo: %s
        &crate::lang::trf!("modmsg.hud_widget.combo", count),
        style.text,
    );
}

pub fn draw_reach(p: &mut Painter, _snap: &Snapshot) {
    if !store().flag(setting::REACH) {
        return;
    }
    let Some(n) = REACH
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .hundredths(now_secs())
    else {
        return;
    };
    let style = hud_style();
    let mut panel = TextPanel::styled(p, REACH_W, style.background, style.shadow);
    panel.text(
        // en: Reach: %s
        &crate::lang::trf!("modmsg.hud_widget.reach", format_hundredths(n)),
        style.text,
    );
}

#[cfg(test)]
mod hud_widget_tests {
    use super::*;

    #[test]
    fn hud_info_combo_confirms_hits_and_expires() {
        let mut c = ComboTracker::default();
        c.attacked(7, 10.0);
        c.hurt(7, None, 10.5);
        assert_eq!(c.count(11.0), 1);
        c.attacked(8, 12.0);
        c.hurt(9, None, 12.5);
        assert_eq!(c.count(12.5), 1);
        c.attacked(8, 13.0);
        c.hurt(8, Some(true), 13.2);
        assert_eq!(c.count(13.5), 2);
        c.broken();
        assert_eq!(c.count(13.6), 0);
        c.attacked(8, 14.0);
        c.hurt(8, Some(true), 14.2);
        assert_eq!(c.count(17.3), 0);
    }

    #[test]
    fn hud_info_reach_keeps_hundredths_for_three_seconds() {
        let mut r = ReachTracker::default();
        r.hit(3.054, 20.0);
        assert_eq!(r.hundredths(22.9), Some(305));
        assert_eq!(format_hundredths(305), "3.05");
        assert_eq!(r.hundredths(23.1), None);
    }

    #[test]
    fn hud_info_held_count_matches_items_and_arrows() {
        use crate::session::SlotStack;
        let stack = |item: &'static str, count: u8| SlotStack {
            item,
            count,
            ..Default::default()
        };
        let mut hotbar = vec![SlotStack::default(); 10];
        hotbar[0] = stack("diamond_pickaxe", 1);
        let mut menu = vec![SlotStack::default(); 46];
        menu[36] = stack("diamond_pickaxe", 1);
        // A single non-ranged item is not worth a widget.
        assert!(held_count(&hotbar, &menu, 0).is_none());
        menu[10] = stack("diamond_pickaxe", 1);
        menu[11] = stack("diamond_pickaxe", 2);
        let held = held_count(&hotbar, &menu, 0).unwrap();
        assert_eq!(held.total, 4);
        // Bows count arrows, including the off hand.
        hotbar[0] = stack("bow", 1);
        menu[36] = stack("bow", 1);
        menu[45] = stack("arrow", 3);
        let held = held_count(&hotbar, &menu, 0).unwrap();
        assert_eq!(held.total, 3);
        assert_eq!(held.stack.item, "arrow");
    }

    #[test]
    fn hud_info_widget_style_matches_horizon_defaults() {
        assert_eq!(background_alpha(47), 120);
        assert_eq!(background_alpha(0), 0);
        assert_eq!(background_alpha(100), 255);
        assert_eq!(background_alpha(150), 255);
        assert_eq!(hud_background(true, 47.0), Some(0x7800_0000));
        assert_eq!(hud_background(false, 47.0), None);
        assert_eq!(hud_background(true, -5.0), Some(0x0000_0000));
        assert_eq!(
            crate::modules::extra_hud::HudTextColour::White.argb(),
            0xFFFF_FFFF
        );
        assert_eq!(
            crate::modules::extra_hud::HudTextColour::Black.argb(),
            0xFF00_0000
        );
    }

    #[test]
    fn hud_info_fps_coords_and_facing_helpers() {
        assert_eq!(fps_round(59.6), 60);
        assert_eq!(fps_round(-1.0), 0);
        assert_eq!(block_coords([1.9, 64.0, -0.1]), [1, 64, -1]);
        assert_eq!(facing_from_camera_yaw(0.0), "north");
        assert_eq!(facing_from_camera_yaw(90.0), "west");
        assert_eq!(facing_from_camera_yaw(180.0), "south");
        assert_eq!(facing_from_camera_yaw(270.0), "east");
        assert_eq!(facing_from_camera_yaw(-450.0), "east");
    }

    #[test]
    fn hud_info_effect_lines_show_level_and_time_in_vanilla_order() {
        use crate::play::mob_effects::{MobEffectInstance, format_duration};
        let effect = |id: &str, amplifier: i32, duration: i32| MobEffectInstance {
            id: id.to_string(),
            amplifier,
            duration,
            ambient: false,
            show_icon: true,
            blend: [0.0, 0.0],
        };
        let lines = effect_lines(
            &[
                effect("speed", 1, 2400),
                effect("night_vision", 0, -1),
            ],
            20.0,
        );
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0].1, "02:00");
        assert_eq!(lines[1].1, format_duration(-1, 1.0, 20.0));
    }
}


pub const TEXT_H: f32 = WIDGET_H;

/// Per-tick HUD readout published from the client thread (latency and held count).
#[derive(Clone, Default)]
pub struct Readout {
    pub ping: Option<i32>,
    pub speed: u32,
    pub held: Option<std::sync::Arc<HeldCount>>,
}

pub(crate) fn readout(
    bot: &azalea::Client,
    _x: f64,
    _z: f64,
    held: Option<std::sync::Arc<HeldCount>>,
) -> Readout {
    if !super::enabled() {
        return Readout::default();
    }
    let s = store();
    let ping = if s.flag(setting::PING) {
        let own = bot
            .component::<azalea::player::GameProfileComponent>()
            .map(|p| p.0.uuid.as_u128())
            .unwrap_or(0);
        crate::client::tablist::with_lookup(|l| l.latency(own)).filter(|&ms| ms > 0)
    } else {
        None
    };
    Readout {
        ping,
        speed: 0,
        held,
    }
}

fn count_held(slots: &[azalea_inventory::ItemStack], selected: usize) -> Option<(usize, u32)> {
    use azalea_inventory::ItemStack;
    use azalea_registry::builtin::ItemKind;
    let held = slots
        .get(36 + selected)?
        .as_present()
        .filter(|s| !s.is_empty())?;
    let ranged = matches!(held.known_kind(), Some(ItemKind::Bow | ItemKind::Crossbow));
    let (mut icon, mut total) = (None, 0u32);
    for i in std::iter::once(45).chain(36..45).chain(9..36) {
        let Some(s) = slots
            .get(i)
            .and_then(ItemStack::as_present)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        let counts = if ranged {
            matches!(
                s.known_kind(),
                Some(ItemKind::Arrow | ItemKind::SpectralArrow | ItemKind::TippedArrow)
            )
        } else {
            s.is_same_item_and_components(held)
        };
        if counts {
            icon.get_or_insert(i);
            total += s.count as u32;
        }
    }
    if !ranged && total == 1 && azalea_inventory::bundle::max_stack_size(held) <= 1 {
        return None;
    }
    icon.map(|i| (i, total))
}

/// Raw inventory lookup for the tick thread: which slot holds the counted item and the total.
pub(crate) fn held(slots: &[azalea_inventory::ItemStack], selected: usize) -> Option<(usize, u32)> {
    (super::enabled() && store().flag(setting::HELD))
        .then(|| count_held(slots, selected))
        .flatten()
}
