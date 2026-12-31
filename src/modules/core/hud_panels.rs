#![cfg_attr(not(feature = "click_gui"), allow(unused_imports))]

use bevy::math::Vec2;

use crate::gui::Snapshot;
use crate::gui::hud_layout::{Anchor, ElementId, Hud, ModPanel};
use crate::gui::painter::Painter;
use crate::lang::Key;
use crate::modules::registry::{Id, extra_hud, handle};
use crate::modules::store;

pub struct Panel {
    pub module: Id,
    pub toggle: Option<handle::Toggle>,
    pub def: ModPanel,
    pub label: Key,
    pub draw: fn(&mut Painter, &Snapshot),
}

#[cfg(feature = "click_gui")]
const PANELS: &[Panel] = &[
    Panel {
        module: Id::ExtraHud,
        toggle: None,
        def: ModPanel {
            key: "mod:builtin.extra_hud/armor",
            label: "",
            w: 82.0,
            h: 34.0,
            anchor: Anchor::Bottom,
            offset: Vec2::new(-168.0, 0.0),
        },
        // en: Armor
        label: Key::of("modmsg.hud_panel.armor"),
        draw: crate::modules::extra_hud::draw_armor,
    },
    Panel {
        module: Id::SeedCracker,
        toggle: None,
        def: ModPanel {
            key: "mod:builtin.seed_cracker/progress",
            label: "",
            w: crate::modules::seed_cracker::HUD_W,
            h: crate::modules::seed_cracker::HUD_H,
            anchor: Anchor::TopLeft,
            offset: Vec2::new(2.0, 40.0),
        },
        // en: Seed Cracker
        label: Key::of("modmsg.hud_panel.seed_cracker"),
        draw: crate::modules::seed_cracker::draw_hud,
    },
    Panel {
        module: Id::AutoMine,
        toggle: None,
        def: ModPanel {
            key: "mod:builtin.auto_mine/progress",
            label: "",
            w: crate::modules::auto_mine::hud::HUD_W,
            h: crate::modules::auto_mine::hud::HUD_H,
            anchor: Anchor::TopLeft,
            offset: Vec2::new(2.0, 100.0),
        },
        // en: AutoMine
        label: Key::of("modmsg.hud_panel.auto_mine"),
        draw: crate::modules::auto_mine::hud::draw,
    },
    Panel {
        module: Id::AutoFarm,
        toggle: None,
        def: ModPanel {
            key: "mod:builtin.farmer/progress",
            label: "",
            w: crate::modules::farmer::hud::HUD_W,
            h: crate::modules::farmer::hud::HUD_H,
            anchor: Anchor::TopLeft,
            offset: Vec2::new(2.0, 130.0),
        },
        // en: AutoFarm
        label: Key::of("modmsg.hud_panel.auto_farm"),
        draw: crate::modules::farmer::hud::draw,
    },
    Panel {
        module: Id::ExtraHud,
        toggle: Some(extra_hud::PING),
        def: ModPanel {
            key: "mod:builtin.extra_hud/ping",
            label: "",
            w: crate::modules::extra_hud::widgets::PING_W,
            h: crate::modules::extra_hud::widgets::TEXT_H,
            anchor: Anchor::TopLeft,
            offset: Vec2::new(2.0, 2.0),
        },
        // en: Ping
        label: Key::of("modmsg.hud_panel.ping"),
        draw: crate::modules::extra_hud::widgets::draw_ping,
    },
    Panel {
        module: Id::ExtraHud,
        toggle: Some(extra_hud::CLOCK),
        def: ModPanel {
            key: "mod:builtin.extra_hud/clock",
            label: "",
            w: crate::modules::extra_hud::widgets::CLOCK_W,
            h: crate::modules::extra_hud::widgets::TEXT_H,
            anchor: Anchor::TopLeft,
            offset: Vec2::new(80.0, 2.0),
        },
        // en: Clock
        label: Key::of("modmsg.hud_panel.clock"),
        draw: crate::modules::extra_hud::widgets::draw_clock,
    },
    Panel {
        module: Id::ExtraHud,
        toggle: Some(extra_hud::SPEED),
        def: ModPanel {
            key: "mod:builtin.extra_hud/speed",
            label: "",
            w: crate::modules::extra_hud::widgets::SPEED_W,
            h: crate::modules::extra_hud::widgets::TEXT_H,
            anchor: Anchor::TopLeft,
            offset: Vec2::new(2.0, 21.0),
        },
        // en: Speed
        label: Key::of("modmsg.hud_panel.speed"),
        draw: crate::modules::extra_hud::widgets::draw_speed,
    },
    Panel {
        module: Id::ExtraHud,
        toggle: Some(extra_hud::HELD),
        def: ModPanel {
            key: "mod:builtin.extra_hud/held",
            label: "",
            w: crate::modules::extra_hud::widgets::HELD_W,
            h: crate::modules::extra_hud::widgets::HELD_H,
            anchor: Anchor::TopLeft,
            offset: Vec2::new(96.0, 21.0),
        },
        // en: Held item count
        label: Key::of("modmsg.hud_panel.held"),
        draw: crate::modules::extra_hud::widgets::draw_held,
    },
    Panel {
        module: Id::Keystrokes,
        toggle: None,
        def: ModPanel {
            key: "mod:builtin.keystrokes/keys",
            label: "",
            w: crate::modules::keystrokes::WIDTH,
            h: crate::modules::keystrokes::HEIGHT,
            anchor: Anchor::BottomRight,
            offset: Vec2::new(2.0, 2.0),
        },
        // en: Keystrokes
        label: Key::of("modmsg.hud_panel.keystrokes"),
        draw: crate::modules::keystrokes::draw,
    },
    Panel {
        module: Id::FightHud,
        toggle: None,
        def: ModPanel {
            key: "mod:builtin.fight_hud/fight",
            label: "",
            w: crate::modules::fight_hud::WIDTH,
            h: crate::modules::fight_hud::HEIGHT,
            anchor: Anchor::Left,
            offset: Vec2::new(2.0, 0.0),
        },
        // en: Fight HUD
        label: Key::of("modmsg.hud_panel.fight_hud"),
        draw: crate::modules::fight_hud::draw,
    },
    Panel {
        module: Id::Minimap,
        toggle: None,
        def: ModPanel {
            key: "mod:builtin.minimap/map",
            label: "",
            w: crate::modules::minimap::WIDTH,
            h: crate::modules::minimap::HEIGHT,
            anchor: Anchor::TopRight,
            offset: Vec2::new(6.0, 6.0),
        },
        // en: Minimap
        label: Key::of("modmsg.hud_panel.minimap"),
        draw: crate::modules::minimap::draw,
    },
    Panel {
        module: Id::ExtraHud,
        toggle: Some(extra_hud::SERVER),
        def: ModPanel {
            key: "mod:builtin.extra_hud/server",
            label: "",
            w: crate::modules::extra_hud::SERVER_W,
            h: crate::modules::extra_hud::WIDGET_H,
            anchor: Anchor::TopRight,
            offset: Vec2::new(6.0, 120.0),
        },
        // en: Server address
        label: Key::of("modmsg.hud_panel.server"),
        draw: crate::modules::extra_hud::draw_server,
    },
    Panel {
        module: Id::ExtraHud,
        toggle: Some(extra_hud::COMBO),
        def: ModPanel {
            key: "mod:builtin.extra_hud/combo",
            label: "",
            w: crate::modules::extra_hud::COMBO_W,
            h: crate::modules::extra_hud::WIDGET_H,
            anchor: Anchor::TopRight,
            offset: Vec2::new(6.0, 163.0),
        },
        // en: Combo counter
        label: Key::of("modmsg.hud_panel.combo"),
        draw: crate::modules::extra_hud::draw_combo,
    },
    Panel {
        module: Id::ExtraHud,
        toggle: Some(extra_hud::REACH),
        def: ModPanel {
            key: "mod:builtin.extra_hud/reach",
            label: "",
            w: crate::modules::extra_hud::REACH_W,
            h: crate::modules::extra_hud::WIDGET_H,
            anchor: Anchor::TopRight,
            offset: Vec2::new(6.0, 184.0),
        },
        // en: Reach
        label: Key::of("modmsg.hud_panel.reach"),
        draw: crate::modules::extra_hud::draw_reach,
    },
    Panel {
        module: Id::ExtraHud,
        toggle: Some(extra_hud::EFFECTS),
        def: ModPanel {
            key: "mod:builtin.extra_hud/effects",
            label: "",
            w: crate::modules::extra_hud::EFFECTS_W,
            h: crate::modules::extra_hud::WIDGET_H,
            anchor: Anchor::TopRight,
            offset: Vec2::new(6.0, 206.0),
        },
        // en: Active effects
        label: Key::of("modmsg.hud_panel.effects"),
        draw: crate::modules::extra_hud::draw_effects,
    },
    Panel {
        module: Id::ExtraHud,
        toggle: Some(extra_hud::COORDS),
        def: ModPanel {
            key: "mod:builtin.extra_hud/coords",
            label: "",
            w: crate::modules::extra_hud::COORDS_W,
            h: crate::modules::extra_hud::WIDGET_H,
            anchor: Anchor::TopLeft,
            offset: Vec2::new(2.0, 201.0),
        },
        // en: Coordinates
        label: Key::of("modmsg.hud_panel.coords"),
        draw: crate::modules::extra_hud::draw_coords,
    },
    Panel {
        module: Id::ExtraHud,
        toggle: Some(extra_hud::FPS),
        def: ModPanel {
            key: "mod:builtin.extra_hud/fps",
            label: "",
            w: crate::modules::extra_hud::FPS_W,
            h: crate::modules::extra_hud::WIDGET_H,
            anchor: Anchor::TopLeft,
            offset: Vec2::new(2.0, 230.0),
        },
        // en: FPS
        label: Key::of("modmsg.hud_panel.fps"),
        draw: crate::modules::extra_hud::draw_fps,
    },
    Panel {
        module: Id::ExtraHud,
        toggle: Some(extra_hud::CPS),
        def: ModPanel {
            key: "mod:builtin.extra_hud/cps",
            label: "",
            w: crate::modules::extra_hud::CPS_W,
            h: crate::modules::extra_hud::WIDGET_H,
            anchor: Anchor::TopLeft,
            offset: Vec2::new(2.0, 250.0),
        },
        // en: Clicks per second
        label: Key::of("modmsg.hud_panel.cps"),
        draw: crate::modules::extra_hud::draw_cps,
    },

];
#[cfg(not(feature = "click_gui"))]
const PANELS: &[Panel] = &[];

pub struct TextPanel<'p, 'a> {
    p: &'p mut Painter<'a>,
    w: f32,
    y: f32,
    background: Option<u32>,
    shadow: bool,
}

impl<'p, 'a> TextPanel<'p, 'a> {
    pub const PAD: f32 = 4.0;
    pub const BACKGROUND: u32 = 0x9000_0000;
    pub const ICONS_H: f32 = 18.0;
    const BAR_H: f32 = 3.0;
    const BAR_GAP: f32 = 2.0;
    const BAR_BACK: u32 = 0xFF40_4040;

    pub const fn height(lines: usize, bars: usize) -> f32 {
        Self::PAD * 2.0
            + crate::text::LINE_HEIGHT * lines as f32
            + (Self::BAR_H + Self::BAR_GAP * 2.0) * bars as f32
    }

    pub fn new(p: &'p mut Painter<'a>, w: f32) -> Self {
        Self::styled(p, w, Some(Self::BACKGROUND), true)
    }

    /// A panel with the widget's optional background box and text shadow.
    pub fn styled(p: &'p mut Painter<'a>, w: f32, background: Option<u32>, shadow: bool) -> Self {
        TextPanel {
            p,
            w,
            y: Self::PAD,
            background,
            shadow,
        }
    }

    fn row(&mut self, h: f32) {
        if let Some(background) = self.background {
            let top = if self.y == Self::PAD { 0.0 } else { self.y };
            self.p
                .fill(0.0, top, self.w, self.y + h - top, background);
        }
    }

    pub fn text(&mut self, text: &str, rgb: u32) {
        self.row(crate::text::LINE_HEIGHT);
        let inner = self.w - Self::PAD * 2.0;
        let font = &self.p.atlas.font;
        let shown = if font.width_str(text) <= inner {
            std::borrow::Cow::Borrowed(text)
        } else {
            let mut cut = String::new();
            for c in text.chars() {
                cut.push(c);
                if font.width_str(&cut) + font.width_str("...") > inner {
                    cut.pop();
                    break;
                }
            }
            std::borrow::Cow::Owned(cut + "...")
        };
        self.p
            .text_plain(&shown, Self::PAD, self.y, rgb, self.shadow);
        self.y += crate::text::LINE_HEIGHT;
    }

    /// A line with a left label and a right-aligned detail, as Horizon draws
    /// effect names with their time left on the right edge of the panel.
    pub fn detail(&mut self, left: &str, right: &str, rgb: u32, detail_rgb: u32) {
        self.row(crate::text::LINE_HEIGHT);
        let inner = self.w - Self::PAD * 2.0;
        let font = &self.p.atlas.font;
        let right_w = font.width_str(right);
        let gap = 4.0;
        let left_max = (inner - right_w - gap).max(0.0);
        let shown = if font.width_str(left) <= left_max {
            std::borrow::Cow::Borrowed(left)
        } else {
            let mut cut = String::new();
            for c in left.chars() {
                cut.push(c);
                if font.width_str(&cut) + font.width_str("...") > left_max {
                    cut.pop();
                    break;
                }
            }
            std::borrow::Cow::Owned(cut + "...")
        };
        self.p
            .text_plain(&shown, Self::PAD, self.y, rgb, self.shadow);
        let x = (self.w - Self::PAD - right_w).max(Self::PAD);
        self.p
            .text_plain(right, x, self.y, detail_rgb, self.shadow);
        self.y += crate::text::LINE_HEIGHT;
    }

    pub fn bar(&mut self, share: f32, rgb: u32) {
        self.row(Self::BAR_H + Self::BAR_GAP * 2.0);
        let inner = self.w - Self::PAD * 2.0;
        let y = self.y + Self::BAR_GAP;
        self.p
            .fill(Self::PAD, y, inner, Self::BAR_H, Self::BAR_BACK);
        let share = share.clamp(0.0, 1.0);
        if share > 0.0 {
            self.p.fill(
                Self::PAD,
                y,
                (inner * share).max(1.0),
                Self::BAR_H,
                0xFF00_0000 | rgb,
            );
        }
        self.y = y + Self::BAR_H + Self::BAR_GAP;
    }

    pub fn icons(&mut self, ids: &[&str]) {
        self.row(Self::ICONS_H);
        for (i, id) in ids.iter().enumerate() {
            self.p
                .item_icon(id, Self::PAD + 17.0 * i as f32, self.y + 1.0);
        }
        self.y += Self::ICONS_H;
    }
}

impl Drop for TextPanel<'_, '_> {
    fn drop(&mut self) {
        if self.y > Self::PAD
            && let Some(background) = self.background
        {
            self.p
                .fill(0.0, self.y, self.w, Self::PAD, background);
        }
    }
}

pub const COUNT: usize = PANELS.len();
const _: () = assert!(COUNT <= crate::gui::hud_layout::MOD_PANELS);

pub fn def(i: usize) -> Option<ModPanel> {
    PANELS.get(i).map(|p| ModPanel {
        label: p.label.get(),
        ..p.def
    })
}

pub fn draw(p: &mut Painter, vw: f32, vh: f32, snap: &Snapshot, hud: &mut Hud) {
    let s = store();
    for (i, panel) in PANELS.iter().enumerate() {
        if s.enabled(panel.module) && panel.toggle.is_none_or(|t| s.flag(t)) {
            hud.draw(p, vw, vh, ElementId::mod_panel_slot(i), |p| {
                (panel.draw)(p, snap)
            });
        }
    }
}
