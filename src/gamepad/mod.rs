use std::collections::HashSet;
use std::hash::Hash;
use std::sync::atomic::{AtomicBool, Ordering};

use bevy::input::ButtonInput;
use bevy::input::gamepad::{Gamepad, GamepadButton};
use bevy::input::touch::Touches;
use bevy::math::Vec2;
use bevy::prelude::*;

use crate::gui::keybinds::{Action, HOTBAR, PadInput};
use crate::gui::painter::Painter;
use crate::gui::render::GuiInput;
use crate::gui::{GuiState, Screen};
use crate::renderer::input::{CameraAngles, CameraView, apply_look};
use crate::renderer::systems::Shared;
use crate::session::Gamemode;

#[cfg(any(target_os = "android", test))]
mod android;
pub(crate) mod radial;
pub(crate) mod settings;

use radial::{RadialMenu, RadialSettings, RadialStick, Tilt};
use settings::{PadAction, Profile, STORE};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Axes {
    left: Vec2,
    right: Vec2,
}

impl Axes {
    fn with_sticks_of(self, profile: &Profile) -> Axes {
        if !profile.swap_sticks {
            return self;
        }
        Axes {
            left: self.right,
            right: self.left,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Walk {
    forward: bool,
    back: bool,
    left: bool,
    right: bool,
}

static IN_USE: AtomicBool = AtomicBool::new(false);

pub(crate) fn in_use() -> bool {
    IN_USE.load(Ordering::Relaxed)
}

const CLICK: [GamepadButton; 2] = [GamepadButton::South, GamepadButton::North];
const RIGHT_CLICK: [GamepadButton; 1] = [GamepadButton::West];
const SHIFT: [GamepadButton; 1] = [GamepadButton::North];
const CLOSE: [GamepadButton; 2] = [GamepadButton::East, GamepadButton::Start];
const DPAD: [GamepadButton; 4] = [
    GamepadButton::DPadUp,
    GamepadButton::DPadDown,
    GamepadButton::DPadLeft,
    GamepadButton::DPadRight,
];

/// Horizon's stick keys: tilt past this fraction of the radial deadzone-rescaled travel.
const KEY_TILT: f32 = 0.3;
/// Keys already held stay held down to this tilt (5% hysteresis).
const KEY_TILT_MARGIN: f32 = 0.05;
/// Eight-way sector edge: tan(22.5°).
const SECTOR_EDGE: f32 = 0.414_213_57;
/// Keep the previous heading within cos(25.5°), a 3° margin around sector edges.
const SECTOR_KEEP_COS: f32 = 0.902_585_3;
const LOOK_DEGREES_PER_SEC: Vec2 = Vec2::new(220.0, 140.0);
const CURSOR_HEIGHTS_PER_SEC: f32 = 0.9;
const CURSOR_STEP: f32 = 18.0;
const STEP_REPEAT_DELAY: f32 = 0.35;
const STEP_REPEAT: f32 = 0.09;
/// Horizon's controller drop: a tap throws one item; holding repeats after this delay.
const DROP_REPEAT_DELAY: f32 = 0.35;
const DROP_REPEAT: f32 = 0.09;
/// After holding drop this long each repeat throws what is left of the stack.
const DROP_STACK_HOLD: f32 = 1.0;
const SCROLL_NOTCHES_PER_SEC: f32 = 14.0;

fn read_pads<'a>(
    gamepads: impl IntoIterator<Item = &'a Gamepad>,
    profile: &Profile,
) -> (Vec<GamepadButton>, Axes) {
    let screen = |stick: Vec2| Vec2::new(stick.x, -stick.y);
    let stronger = |held: Vec2, stick: Vec2| {
        if stick.length() > held.length() {
            stick
        } else {
            held
        }
    };
    let mut pressed = Vec::new();
    let mut axes = Axes::default();
    for gamepad in gamepads {
        for button in GamepadButton::all() {
            if !pressed.contains(&button) && button_down(gamepad, button, profile) {
                pressed.push(button);
            }
        }
        axes.left = stronger(axes.left, screen(gamepad.left_stick()));
        axes.right = stronger(axes.right, screen(gamepad.right_stick()));
    }
    (pressed, axes.with_sticks_of(profile))
}

fn button_down(gamepad: &Gamepad, button: GamepadButton, profile: &Profile) -> bool {
    let tapped = gamepad.just_pressed(button);
    match button {
        GamepadButton::LeftTrigger2 | GamepadButton::RightTrigger2 => {
            let pulled = gamepad.get(button).unwrap_or(0.0) > profile.trigger_point();
            pulled || (tapped && !gamepad.pressed(button))
        }
        _ => gamepad.pressed(button) || tapped,
    }
}

/// Radial deadzone with rescaling to the full 0..1 range. `stick` is in screen axes
/// (x right, y down); the result is also in screen axes.
fn stick_move_vector(stick: Vec2, deadzone: f32) -> Option<Vec2> {
    let len = stick.length();
    if !len.is_finite() || deadzone >= 1.0 || len <= deadzone {
        return None;
    }
    let scaled = ((len - deadzone) / (1.0 - deadzone)).min(1.0);
    let v = stick / len * scaled;
    (v != Vec2::ZERO && v.x.is_finite() && v.y.is_finite()).then_some(v)
}

impl Walk {
    /// Unit heading in screen axes from the held direction keys.
    fn heading(self) -> Option<Vec2> {
        let x = self.right as i32 as f32 - self.left as i32 as f32;
        let y = self.back as i32 as f32 - self.forward as i32 as f32;
        let v = Vec2::new(x, y);
        (v != Vec2::ZERO).then(|| v.normalize())
    }
}

fn sector_keys(v: Vec2) -> Walk {
    let along = v.y.abs() > SECTOR_EDGE * v.x.abs();
    let across = v.x.abs() > SECTOR_EDGE * v.y.abs();
    Walk {
        forward: along && v.y < 0.0,
        back: along && v.y > 0.0,
        left: across && v.x < 0.0,
        right: across && v.x > 0.0,
    }
}

fn eight_direction_keys(v: Vec2) -> Walk {
    if v.length() < KEY_TILT {
        return Walk::default();
    }
    sector_keys(v)
}

fn eight_direction_keys_held(v: Vec2, previous: Walk) -> Walk {
    if previous == Walk::default() {
        return eight_direction_keys(v);
    }
    let len = v.length();
    if len < KEY_TILT - KEY_TILT_MARGIN {
        return Walk::default();
    }
    if let Some(heading) = previous.heading()
        && v.dot(heading) / len >= SECTOR_KEEP_COS
    {
        return previous;
    }
    sector_keys(v)
}

fn stick_walk(stick: Vec2, deadzone: f32) -> Walk {
    stick_walk_held(stick, deadzone, Walk::default())
}

fn stick_walk_held(stick: Vec2, deadzone: f32, previous: Walk) -> Walk {
    let Some(v) = stick_move_vector(stick, deadzone) else {
        return Walk::default();
    };
    eight_direction_keys_held(v, previous)
}

fn curve(stick: Vec2, profile: &Profile) -> Vec2 {
    let deadzone = profile.look_deadzone();
    let len = stick.length();
    if len <= deadzone {
        return Vec2::ZERO;
    }
    let t = ((len - deadzone) / (1.0 - deadzone)).min(1.0);
    stick / len * t.powf(profile.look_exponent())
}

#[derive(Clone, Copy)]
struct Modes {
    flying: bool,
    toggle_sprint: bool,
    hold_sneak: bool,
}

#[derive(Resource, Default)]
pub(crate) struct Pad {
    buttons: ButtonInput<GamepadButton>,
    blocked: HashSet<GamepadButton>,
    walk: Walk,
    axes: Axes,
    in_world: bool,
    sneak: bool,
    sprint: bool,
    respawns: u32,
    cursor: Option<Vec2>,
    /// Last physical mouse position seen in a menu, and whether the pointer is
    /// still the mouse's (rather than moved by the stick or D-pad).
    mouse_seen: Option<Vec2>,
    mouse_aimed: bool,
    menu_screen: Option<Screen>,
    next_step: f32,
    scroll: f32,
    drop_since: Option<f32>,
    drop_next: f32,
    drop_stack: bool,
    radial: RadialMenu,
    radial_cfg: RadialSettings,
    radial_stick_active: usize,
    radial_extra: Option<Action>,
    radial_hotbar: i32,
    radial_swallow: bool,
    radial_block_hotbar: bool,
    /// The narrator said the page shown, and the slot selected.
    radial_page_said: bool,
    radial_said: radial::Settle<(usize, usize)>,
}

impl Pad {
    fn down(&self, buttons: impl IntoIterator<Item = GamepadButton>) -> bool {
        self.buttons.any_pressed(buttons)
    }

    fn just(&self, buttons: impl IntoIterator<Item = GamepadButton>) -> bool {
        self.buttons.any_just_pressed(buttons)
    }

    fn released(&self, buttons: impl IntoIterator<Item = GamepadButton>) -> bool {
        self.buttons.any_just_released(buttons)
    }

    fn advance(
        &mut self,
        pressed: impl IntoIterator<Item = GamepadButton>,
        walk: Walk,
        in_world: bool,
    ) {
        let pressed: HashSet<GamepadButton> = pressed.into_iter().collect();
        if in_world != self.in_world {
            self.in_world = in_world;
            self.blocked = pressed.clone();
            self.buttons.reset_all();
        }
        self.blocked.retain(|button| pressed.contains(button));
        let held: Vec<GamepadButton> = pressed.difference(&self.blocked).copied().collect();
        hold(&mut self.buttons, &held);
        self.walk = walk;
    }

    fn stand_up(&mut self, connected: bool, respawns: u32) {
        if !connected || respawns != self.respawns {
            self.respawns = respawns;
            self.sneak = false;
        }
    }

    fn capture(&mut self) -> Option<GamepadButton> {
        let captured = settings::bindable().find(|button| self.buttons.just_pressed(*button))?;
        let fresh: Vec<GamepadButton> = self.buttons.get_just_pressed().copied().collect();
        for button in fresh {
            self.blocked.insert(button);
            self.buttons.reset(button);
        }
        Some(captured)
    }

    fn wants(&mut self, modes: Modes, map: &Profile) -> (Vec<Action>, bool) {
        self.wants_at(modes, map, 0.0)
    }

    /// Whether the left stick may move the player this frame. The radial menu frees
    /// the left stick only when it is not the stick aiming the menu (right-stick radial,
    /// or either-stick radial currently using the right stick).
    fn move_allowed(&self) -> bool {
        if !self.in_world {
            return false;
        }
        let radial_open = self.radial.is_open() || self.radial_swallow;
        if !radial_open {
            return true;
        }
        if self.radial_swallow {
            return false;
        }
        match self.radial_cfg.stick {
            RadialStick::Right => true,
            RadialStick::Left => false,
            RadialStick::Either => self.radial_stick_active != 0,
        }
    }

    /// Analog stick movement in `[left, forward]` axes after radial deadzone rescaling.
    fn analog_move(&self, map: &Profile) -> Option<[f32; 2]> {
        if !self.move_allowed() {
            return None;
        }
        let stick = stick_move_vector(self.axes.left, map.move_deadzone())?;
        Some([-stick.x, -stick.y])
    }

    fn wants_at(&mut self, modes: Modes, map: &Profile, now: f32) -> (Vec<Action>, bool) {
        if !self.in_world {
            self.sprint = false;
            self.drop_since = None;
            return (Vec::new(), self.just(CLOSE));
        }

        let radial_open = self.radial.is_open() || self.radial_swallow;
        let normal = !radial_open;
        let move_ok = self.move_allowed();
        let sneak_button = [map.button(PadAction::Sneak)];
        let sprint_button = [map.button(PadAction::Sprint)];
        let hold_sneak = modes.flying || modes.hold_sneak;
        if hold_sneak {
            self.sneak = false;
        } else if normal && self.just(sneak_button) {
            self.sneak = !self.sneak;
        }
        let sneak = normal
            && if hold_sneak {
                self.down(sneak_button)
            } else {
                self.sneak
            };

        let sprint = normal
            && if modes.toggle_sprint {
                self.down(sprint_button)
            } else {
                if self.just(sprint_button) {
                    self.sprint = true;
                }
                if !self.walk.forward {
                    self.sprint = false;
                }
                self.sprint
            };

        let drop_button = [map.button(PadAction::Drop)];
        let drop_down = normal && self.down(drop_button);
        let drop_just = normal && self.just(drop_button);
        let (drop_emit, drop_stack) = if !drop_down {
            self.drop_since = None;
            (false, false)
        } else if drop_just {
            self.drop_since = Some(now);
            self.drop_next = now + DROP_REPEAT_DELAY;
            (true, false)
        } else if let Some(since) = self.drop_since {
            if now >= self.drop_next {
                self.drop_next = now + DROP_REPEAT;
                (true, now - since >= DROP_STACK_HOLD)
            } else {
                (false, false)
            }
        } else {
            (false, false)
        };
        self.drop_stack = drop_stack;
        let down = |action: PadAction| normal && self.down([map.button(action)]);
        let held = [
            (move_ok && self.walk.forward, Action::Forward),
            (move_ok && self.walk.back, Action::Back),
            (move_ok && self.walk.left, Action::Left),
            (move_ok && self.walk.right, Action::Right),
            (down(PadAction::Jump), Action::Jump),
            (sneak, Action::Sneak),
            (sprint, Action::Sprint),
            (down(PadAction::Attack), Action::Attack),
            (down(PadAction::Use), Action::Use),
            (down(PadAction::PickBlock), Action::PickItem),
            (down(PadAction::Inventory), Action::Inventory),
            (down(PadAction::SwapOffhand), Action::SwapOffhand),
            (drop_emit, Action::Drop),
            (down(PadAction::Perspective), Action::TogglePerspective),
            (down(PadAction::Chat), Action::Chat),
            (down(PadAction::PlayerList), Action::PlayerList),
        ];
        let mut actions: Vec<Action> = held
            .into_iter()
            .filter_map(|(on, action)| on.then_some(action))
            .collect();
        if let Some(extra) = self.radial_extra.take() {
            actions.push(extra);
        }
        let back = !radial_open && self.just([map.button(PadAction::Pause)]);
        (actions, back)
    }

    fn radial_step(&mut self, map: &Profile, cfg: &RadialSettings, now: f32) {
        self.radial_swallow = false;
        self.radial_block_hotbar = false;
        self.radial_extra = None;
        if !self.in_world {
            if self.radial.is_open() {
                self.radial.cancel();
            }
            return;
        }
        let tilt = Tilt::for_deadzone(map.look_deadzone());
        let sticks = [self.axes.left, self.axes.right];
        self.radial.sample(sticks, now);
        let opener = map.button(PadAction::Radial);
        let opener_just = self.just([opener]);
        let opener_up = self.released([opener]);
        let south_just = self.just([GamepadButton::South]);
        let east_just = self.just([GamepadButton::East, GamepadButton::Start]);

        if !self.radial.is_open() {
            if opener_just {
                self.radial_block_hotbar = true;
                let which = match cfg.stick {
                    RadialStick::Right => 1,
                    RadialStick::Left => 0,
                    RadialStick::Either => {
                        if sticks[0].length() > sticks[1].length() {
                            0
                        } else {
                            1
                        }
                    }
                };
                self.radial_stick_active = which;
                self.radial.open(which, sticks[which], tilt, now);
                self.radial_page_said = false;
                self.radial_said.reset();
            }
            return;
        }
        self.radial_block_hotbar = true;

        let mut closed = false;
        let mut commit: Option<usize> = None;
        match cfg.mode {
            radial::RadialMode::Hold => {
                if east_just {
                    self.radial.cancel();
                    closed = true;
                } else if opener_up {
                    commit = self.radial.commit(now);
                    closed = true;
                }
            }
            radial::RadialMode::Toggle => {
                if self.radial.latched() {
                    if opener_just || south_just {
                        commit = self.radial.commit_settled(now);
                        closed = true;
                    } else if east_just {
                        self.radial.cancel();
                        closed = true;
                    }
                } else if east_just {
                    self.radial.cancel();
                    closed = true;
                } else if opener_up {
                    self.radial.latch();
                }
            }
        }
        if closed {
            self.radial_swallow = true;
            self.radial_block_hotbar = true;
            if let Some(slot) = commit {
                let action = cfg.page(self.radial.page()).slot(slot).action();
                if let Some(action) = action {
                    if let Some(key) = action.key_action() {
                        self.radial_extra = Some(key);
                    } else {
                        self.radial_hotbar += action.hotbar_step();
                    }
                }
            }
            return;
        }

        let active = match cfg.stick {
            RadialStick::Right => 1,
            RadialStick::Left => 0,
            RadialStick::Either => {
                let current = self.radial_stick_active.min(1);
                let other = 1 - current;
                if sticks[current].length() < tilt.keep && sticks[other].length() >= tilt.select {
                    self.radial_stick_active = other;
                    self.radial.took_over();
                    other
                } else {
                    current
                }
            }
        };
        let stick = sticks[active];
        let pages = cfg.pages.len().max(1);
        let prev = self.just([GamepadButton::LeftTrigger]);
        let next = self.just([GamepadButton::RightTrigger]);
        if (prev || next) && self.radial.turn_page(next, stick, tilt, pages).is_some() {
            self.radial_page_said = false;
            self.radial_said.reset();
        }
        self.radial.update(stick, tilt, now);
        self.radial_narrate(cfg, now);
    }

    /// With the narrator on: the page's name once the overlay shows and after
    /// each page turn, and the selected slot's caption once the selection settles.
    fn radial_narrate(&mut self, cfg: &RadialSettings, now: f32) {
        if crate::narrator::status() == crate::narrator::Status::Off || !self.radial.shown(now) {
            return;
        }
        let page = self.radial.page();
        if !std::mem::replace(&mut self.radial_page_said, true) {
            crate::narrator::say_system_now(&cfg.page(page).label());
        }
        let at = self.radial.selected().map(|slot| (page, slot));
        if let Some((page, slot)) = self.radial_said.poll(at, now) {
            let slot = cfg.page(page).slot(slot);
            let caption = if slot.is_empty() {
                // en: Empty
                crate::lang::tr!("radial.editor_empty").to_owned()
            } else {
                slot.caption().to_owned()
            };
            if !caption.is_empty() {
                crate::narrator::say_system_now(&caption);
            }
        }
    }

    fn point(&mut self, axes: &Axes, size: Vec2, dt: f32, now: f32, profile: &Profile) -> Vec2 {
        let mut at = self.cursor.unwrap_or(size / 2.0);
        at += curve(axes.left, profile) * size.y * CURSOR_HEIGHTS_PER_SEC * dt;

        let axis = |minus: GamepadButton, plus: GamepadButton| {
            self.down([plus]) as i32 - self.down([minus]) as i32
        };
        let step = Vec2::new(
            axis(GamepadButton::DPadLeft, GamepadButton::DPadRight) as f32,
            axis(GamepadButton::DPadUp, GamepadButton::DPadDown) as f32,
        );
        let first = self.just(DPAD);
        if step != Vec2::ZERO && (first || now >= self.next_step) {
            at += step * CURSOR_STEP;
            let wait = if first {
                STEP_REPEAT_DELAY
            } else {
                STEP_REPEAT
            };
            self.next_step = now + wait;
        }

        let at = at.clamp(Vec2::ZERO, (size - 1.0).max(Vec2::ZERO));
        self.cursor = Some(at);
        at
    }

    fn scroll(&mut self, axes: &Axes, dt: f32, profile: &Profile) -> f32 {
        self.scroll -= curve(axes.right, profile).y * SCROLL_NOTCHES_PER_SEC * dt;
        let notches = self.scroll.trunc();
        self.scroll -= notches;
        notches
    }
}

fn hotbar_step(current: u8, step: i32) -> u8 {
    (current as i32 + step).rem_euclid(HOTBAR.len() as i32) as u8
}

fn hold<T: Copy + Eq + Hash + Send + Sync + 'static>(input: &mut ButtonInput<T>, held: &[T]) {
    input.clear();
    let let_go: Vec<T> = input
        .get_pressed()
        .filter(|button| !held.contains(button))
        .copied()
        .collect();
    for button in let_go {
        input.release(button);
    }
    for button in held {
        input.press(*button);
    }
}

fn feed(input: &mut PadInput, actions: &[Action], back: bool) {
    hold(&mut input.held, actions);
    input.back = back;
}

pub(crate) fn register(app: &mut App) {
    #[cfg(target_os = "android")]
    android::install(app);
    app.init_resource::<Pad>()
        .add_systems(PreUpdate, pad_keys.after(bevy::input::InputSystems))
        .add_systems(
            Update,
            pad_play
                .before(crate::renderer::FrameViewSystems)
                .after(crate::gui::render::collect_input)
                .before(crate::gui::render::draw_gui),
        );
}

fn pad_keys(
    time: Res<Time>,
    gamepads: Query<&Gamepad>,
    touches: Option<Res<Touches>>,
    mut lifecycle: bevy::ecs::message::MessageReader<bevy::window::AppLifecycle>,
    mut state: ResMut<GuiState>,
    shared: Res<Shared>,
    mut pad: ResMut<Pad>,
) {
    if lifecycle
        .read()
        .any(|e| *e == bevy::window::AppLifecycle::Suspended)
    {
        STORE.lock().unwrap().flush();
    }
    let on_settings = state.screen == crate::gui::Screen::GamepadSettings;
    let (profile, capturing, radial_cfg) = {
        let mut store = STORE.lock().unwrap();
        if !on_settings {
            store.capturing = None;
            store.flush();
        }
        (
            *store.profile(),
            store.capturing.is_some(),
            store.radial.clone(),
        )
    };
    let (pressed, axes) = read_pads(gamepads.iter(), &profile);
    let deadzone = profile.move_deadzone();
    let analog_stick = stick_move_vector(axes.left, deadzone);
    let walk = stick_walk_held(axes.left, deadzone, pad.walk);
    if !pressed.is_empty()
        || analog_stick.is_some()
        || walk != Walk::default()
        || axes.right.length() > profile.look_deadzone()
    {
        IN_USE.store(true, Ordering::Relaxed);
    } else if gamepads.is_empty() || touches.is_some_and(|t| t.any_just_pressed()) {
        IN_USE.store(false, Ordering::Relaxed);
    }

    let pad = &mut *pad;
    pad.axes = axes;
    pad.advance(pressed, walk, !state.screen.is_open());
    if capturing && let Some(button) = pad.capture() {
        let mut store = STORE.lock().unwrap();
        if let Some(action) = store.capturing.take() {
            store.profile_mut().bind(action, button);
            store.save();
        }
    }
    let (flying, respawns) = {
        let s = shared.0.lock().unwrap();
        (s.session.flying, s.respawns)
    };
    pad.stand_up(!gamepads.is_empty(), respawns);
    let modes = Modes {
        flying: pad.in_world && flying,
        toggle_sprint: state.options.toggle_sprint,
        hold_sneak: state.options.touch_sneak == crate::gui::TouchSneak::Hold,
    };
    pad.radial_cfg = radial_cfg;
    let now = time.elapsed_secs();
    pad.radial_step(&profile, &pad.radial_cfg.clone(), now);
    let (actions, back) = pad.wants_at(modes, &profile, now);
    feed(&mut state.keybinds.pad, &actions, back);
    state.keybinds.pad.drop_stack = pad.drop_stack;
    state.keybinds.pad.analog = pad.analog_move(&profile);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MenuShortcut {
    QuickMove,
    SwapHotbar,
    RightClick,
    PagePrevious,
    PageNext,
    NextCategory,
}

/// Which extra inventory or recipe book action a controller button triggers
/// while it is not acting as the normal virtual-mouse click.
#[allow(clippy::too_many_arguments)]
fn menu_shortcut(
    button: GamepadButton,
    book_visible: bool,
    book_search: bool,
    over_book: bool,
    slots_screen: bool,
    mouse_aimed: bool,
    dragging: bool,
    mouse_down: bool,
) -> Option<MenuShortcut> {
    if book_visible && !book_search && (!mouse_aimed || over_book) {
        return match button {
            GamepadButton::LeftTrigger => Some(MenuShortcut::PagePrevious),
            GamepadButton::RightTrigger => Some(MenuShortcut::PageNext),
            GamepadButton::RightTrigger2 => Some(MenuShortcut::NextCategory),
            _ => None,
        };
    }
    if !(mouse_aimed && slots_screen && !book_search && !over_book && !dragging && !mouse_down) {
        return None;
    }
    match button {
        GamepadButton::LeftTrigger2 => Some(MenuShortcut::QuickMove),
        GamepadButton::LeftTrigger => Some(MenuShortcut::SwapHotbar),
        GamepadButton::RightTrigger => Some(MenuShortcut::RightClick),
        _ => None,
    }
}

fn pad_play(
    time: Res<Time>,
    state: Res<GuiState>,
    shared: Res<Shared>,
    camera: Res<CameraView>,
    mut pad: ResMut<Pad>,
    mut angles: ResMut<CameraAngles>,
    mut input: ResMut<GuiInput>,
) {
    let in_world = !state.screen.is_open();
    if in_world != pad.in_world || !in_use() {
        return;
    }
    let profile = *STORE.lock().unwrap().profile();
    let axes = pad.axes;
    let dt = time.delta_secs();

    if !in_world {
        if pad.menu_screen != Some(state.screen) {
            pad.menu_screen = Some(state.screen);
            pad.mouse_seen = None;
            pad.cursor = input.mouse;
            pad.mouse_aimed = input.mouse.is_some();
        }
        let pointer_scroll = pad.scroll(&axes, dt, &profile);
        let pointer_active = axes.left.length() > profile.move_deadzone()
            || axes.right.length() > profile.look_deadzone()
            || pad.buttons.any_pressed([
                GamepadButton::South,
                GamepadButton::North,
                GamepadButton::West,
                GamepadButton::East,
                GamepadButton::LeftTrigger,
                GamepadButton::RightTrigger,
                GamepadButton::LeftTrigger2,
                GamepadButton::RightTrigger2,
                GamepadButton::DPadUp,
                GamepadButton::DPadDown,
                GamepadButton::DPadLeft,
                GamepadButton::DPadRight,
            ])
            || pointer_scroll != 0.0;
        // The physical mouse always wins when it moves or clicks: the pad takes
        // the pointer over from where the mouse left it instead of jumping back
        // to the cursor's old position. With the pad resting, the mouse keeps
        // working as before.
        if let Some(mouse) = input.mouse
            && pad
                .mouse_seen
                .is_none_or(|seen| (mouse - seen).length_squared() > 0.25)
        {
            pad.mouse_seen = Some(mouse);
            pad.cursor = Some(mouse);
            pad.mouse_aimed = true;
        }
        if (input.left_click || input.right_click || input.middle_click)
            && let Some(mouse) = input.mouse
        {
            pad.cursor = Some(mouse);
            pad.mouse_seen = Some(mouse);
            pad.mouse_aimed = true;
        }
        if !pointer_active {
            return;
        }
        if pad.cursor.is_none()
            && let Some(mouse) = input.mouse
        {
            pad.cursor = Some(mouse);
            pad.mouse_seen = Some(mouse);
            pad.mouse_aimed = true;
        }
        let physical_left = [input.left_click, input.left_down, input.left_release];
        let physical_right = [input.right_click, input.right_down, input.right_release];
        let before = pad.cursor;
        let at = pad.point(&axes, input.size, dt, time.elapsed_secs(), &profile);
        if before.is_some_and(|prev| (at - prev).length_squared() > 0.0001) {
            pad.mouse_aimed = false;
        }
        let mut left = [pad.just(CLICK), pad.down(CLICK), pad.released(CLICK)];
        let mut right = [
            pad.just(RIGHT_CLICK),
            pad.down(RIGHT_CLICK),
            pad.released(RIGHT_CLICK),
        ];
        let mut shift = pad.down(SHIFT) || pad.released(SHIFT);
        let book_visible = state.recipe_book.is_visible();
        let book_search = state.recipe_book.search_focused();
        let over_book = state.recipe_book.pointer_over_panel(at);
        let slots_screen = matches!(state.screen, Screen::Inventory | Screen::Container(_));
        let mouse_down = input.left_down || input.right_down || input.middle_down;
        let shortcut = [
            GamepadButton::LeftTrigger2,
            GamepadButton::LeftTrigger,
            GamepadButton::RightTrigger,
            GamepadButton::RightTrigger2,
        ]
        .into_iter()
        .find(|button| pad.just([*button]))
        .and_then(|button| {
            menu_shortcut(
                button,
                book_visible,
                book_search,
                over_book,
                slots_screen,
                pad.mouse_aimed,
                state.slots.drag.active(),
                mouse_down,
            )
        });
        let mut synthetic = false;
        match shortcut {
            Some(MenuShortcut::QuickMove) => {
                left = [true, false, false];
                shift = true;
                synthetic = true;
            }
            Some(MenuShortcut::SwapHotbar) => {
                let slot = shared
                    .0
                    .lock()
                    .map(|shared| shared.session.hotbar_selected)
                    .unwrap_or(0) as usize;
                if let Some(key) = input.hotbar_keys.get_mut(slot) {
                    *key = true;
                    synthetic = true;
                }
            }
            Some(MenuShortcut::RightClick) => {
                right = [true, false, false];
                synthetic = true;
            }
            Some(MenuShortcut::PagePrevious) => {
                input.page_up = true;
                synthetic = true;
            }
            Some(MenuShortcut::PageNext) => {
                input.page_down = true;
                synthetic = true;
            }
            Some(MenuShortcut::NextCategory) => {
                input.tab = true;
                synthetic = true;
            }
            None => {}
        }
        for i in 0..3 {
            left[i] |= physical_left[i];
            right[i] |= physical_right[i];
        }
        crate::gui::gamepad_menu::point_with_pad(
            &mut input,
            at,
            left,
            right,
            shift,
            pointer_scroll,
        );
        if synthetic {
            // A synthetic transfer or page turn must not join a nearby mouse
            // click into a double-click.
            input.double_click = false;
        }
        return;
    }
    pad.cursor = None;
    pad.scroll = 0.0;
    pad.mouse_seen = None;
    pad.mouse_aimed = false;
    pad.menu_screen = None;

    let radial_uses_right = pad.radial.is_open()
        && match pad.radial_cfg.stick {
            RadialStick::Right => true,
            RadialStick::Left => false,
            RadialStick::Either => pad.radial_stick_active == 1,
        };
    let mut turn = if radial_uses_right {
        Vec2::ZERO
    } else {
        curve(axes.right, &profile)
            * LOOK_DEGREES_PER_SEC
            * dt
            * crate::renderer::input::look_multiplier()
            * crate::modules::zoom::look_ratio()
    };
    if state.options.invert_mouse_x {
        turn.x = -turn.x;
    }
    if state.options.invert_mouse_y {
        turn.y = -turn.y;
    }
    if turn != Vec2::ZERO {
        apply_look(turn.x, turn.y, &mut angles, &shared, camera.free(), dt);
    }

    let mut step = if pad.radial_block_hotbar {
        0
    } else {
        pad.just([profile.button(PadAction::HotbarNext)]) as i32
            - pad.just([profile.button(PadAction::HotbarPrevious)]) as i32
    };
    step += std::mem::take(&mut pad.radial_hotbar);
    if step == 0 {
        return;
    }
    let mut s = shared.0.lock().unwrap();
    if s.session.gamemode != Gamemode::Spectator {
        let current = s.session.hotbar_target.unwrap_or(s.session.hotbar_selected);
        s.session.hotbar_target = Some(hotbar_step(current, step));
    }
}

pub(crate) fn draw_overlay(
    p: &mut Painter,
    pad: &Pad,
    vw: f32,
    vh: f32,
    now: f32,
) {
    if !pad.radial.is_open() || !pad.radial.shown(now) {
        return;
    }
    radial::draw(p, &pad.radial_cfg, &pad.radial, vw, vh);
}

pub(crate) fn draw_cursor(p: &mut Painter, at: Vec2) {
    const EDGE: u32 = 0xFF00_0000;
    const INK: u32 = 0xFFFF_FFFF;
    let (x, y) = (at.x.round(), at.y.round());
    p.fill(x - 5.0, y - 1.0, 11.0, 3.0, EDGE);
    p.fill(x - 1.0, y - 5.0, 3.0, 11.0, EDGE);
    p.fill(x - 4.0, y, 9.0, 1.0, INK);
    p.fill(x, y - 4.0, 1.0, 9.0, INK);
}

#[cfg(test)]
mod tests {
    use super::*;
    use GamepadButton::{
        DPadDown, DPadLeft, DPadRight, East, LeftThumb, LeftTrigger, LeftTrigger2, North,
        RightThumb, RightTrigger2, South, Start,
    };
    use bevy::input::gamepad::GamepadAxis;

    fn pad_in_world() -> Pad {
        let mut pad = Pad::default();
        pad.advance([], STILL, true);
        pad
    }

    const DEFAULT: &Profile = &Profile::DEFAULT;
    const MOVE: f32 = 0.3;
    const STILL: Walk = Walk {
        forward: false,
        back: false,
        left: false,
        right: false,
    };
    const FORWARD: Walk = Walk {
        forward: true,
        ..STILL
    };
    const ON_FOOT: Modes = Modes {
        flying: false,
        toggle_sprint: false,
        hold_sneak: false,
    };
    const FLYING: Modes = Modes {
        flying: true,
        ..ON_FOOT
    };

    #[test]
    fn two_gamepads_fold_into_one_set_of_buttons_and_sticks() {
        let mut first = Gamepad::default();
        first.digital_mut().press(South);
        first.analog_mut().set(GamepadAxis::LeftStickY, 1.0);
        first.analog_mut().set(GamepadAxis::RightStickX, 0.2);
        let mut second = Gamepad::default();
        second.digital_mut().press(East);
        second.digital_mut().release(East);
        second.analog_mut().set(GamepadAxis::LeftStickX, 0.3);
        second.analog_mut().set(GamepadAxis::RightStickX, -0.8);

        let (pressed, axes) = read_pads([&first, &second], DEFAULT);
        assert_eq!(pressed.len(), 2);
        assert!(pressed.contains(&South) && pressed.contains(&East));
        assert_eq!(axes.left, Vec2::new(0.0, -1.0));
        assert_eq!(axes.right, Vec2::new(-0.8, 0.0));

        let swapped = Profile {
            swap_sticks: true,
            ..Profile::DEFAULT
        };
        let (_, axes) = read_pads([&first, &second], &swapped);
        assert_eq!(axes.right, Vec2::new(0.0, -1.0));
    }

    #[test]
    fn the_sneak_button_holds_when_the_sneak_option_says_hold() {
        let hold = Modes {
            hold_sneak: true,
            ..ON_FOOT
        };
        let mut pad = pad_in_world();
        pad.advance([RightThumb], STILL, true);
        assert_eq!(pad.wants(hold, DEFAULT).0, [Action::Sneak]);
        pad.advance([], STILL, true);
        assert!(pad.wants(hold, DEFAULT).0.is_empty());
    }

    #[test]
    fn a_resting_stick_moves_nothing() {
        assert_eq!(stick_walk(Vec2::new(0.1, -0.2), MOVE), STILL);
        assert_eq!(curve(Vec2::new(0.05, 0.05), DEFAULT), Vec2::ZERO);
    }

    #[test]
    fn the_stick_walks_in_eight_directions() {
        assert_eq!(stick_walk(Vec2::new(0.0, -1.0), MOVE), FORWARD);
        assert_eq!(
            stick_walk(Vec2::new(0.0, 1.0), MOVE),
            Walk {
                back: true,
                ..STILL
            }
        );
        assert_eq!(
            stick_walk(Vec2::new(-1.0, 0.0), MOVE),
            Walk {
                left: true,
                ..STILL
            }
        );
        assert_eq!(
            stick_walk(Vec2::new(0.7, -0.7), MOVE),
            Walk {
                right: true,
                ..FORWARD
            }
        );
        assert_eq!(stick_walk(Vec2::new(0.2, -0.9), MOVE), FORWARD);
    }

    #[test]
    fn the_stick_reports_analog_travel_after_the_deadzone() {
        assert_eq!(stick_move_vector(Vec2::new(0.2, 0.0), MOVE), None);
        let half = stick_move_vector(Vec2::new(0.65, 0.0), MOVE).unwrap();
        assert!((half.x - 0.5).abs() < 1e-4);
        assert!(half.y.abs() < 1e-6);
        let full = stick_move_vector(Vec2::new(1.0, 1.0), MOVE).unwrap();
        assert!((full.length() - 1.0).abs() < 1e-4);
        assert_eq!(
            stick_move_vector(Vec2::new(0.0, -1.0), MOVE),
            Some(Vec2::new(0.0, -1.0))
        );
    }

    #[test]
    fn the_stick_keys_keep_their_heading_and_tilt_with_hysteresis() {
        let raw = |angle: f32, scaled: f32| {
            let radians = angle.to_radians();
            Vec2::new(radians.sin(), -radians.cos()) * (MOVE + scaled * (1.0 - MOVE))
        };
        let start = stick_walk(raw(0.0, 0.9), MOVE);
        assert_eq!(start, FORWARD);
        // Past the 22.5° sector edge, but inside the 3° keep margin.
        assert_eq!(stick_walk_held(raw(24.0, 0.9), MOVE, start), FORWARD);
        // Past the margin, the keys take the new sector.
        assert_eq!(
            stick_walk_held(raw(30.0, 0.9), MOVE, start),
            Walk {
                right: true,
                ..FORWARD
            }
        );
        // Held keys survive a drop in tilt, but release below 25%.
        assert_eq!(stick_walk_held(raw(0.0, 0.28), MOVE, start), FORWARD);
        assert_eq!(stick_walk_held(raw(0.0, 0.24), MOVE, start), STILL);
    }

    #[test]
    fn the_look_curve_is_slow_near_the_centre_and_full_at_the_edge() {
        let half = curve(Vec2::new(0.56, 0.0), DEFAULT);
        assert!((half.x - 0.25).abs() < 1e-4);
        assert_eq!(curve(Vec2::new(0.0, -1.0), DEFAULT), Vec2::new(0.0, -1.0));
        let corner = curve(Vec2::new(1.0, 1.0), DEFAULT).length();
        assert!((corner - 1.0).abs() < 1e-4);
    }

    #[test]
    fn the_look_curve_follows_the_profile() {
        let linear = Profile {
            look_curve_tenths: 10,
            look_deadzone_pct: 20,
            ..Profile::DEFAULT
        };
        assert_eq!(curve(Vec2::new(0.15, 0.0), &linear), Vec2::ZERO);
        let half = curve(Vec2::new(0.6, 0.0), &linear);
        assert!((half.x - 0.5).abs() < 1e-4);

        let cubic = Profile {
            look_curve_tenths: 30,
            ..linear
        };
        let half = curve(Vec2::new(0.6, 0.0), &cubic);
        assert!((half.x - 0.125).abs() < 1e-4);
    }

    #[test]
    fn a_trigger_reads_by_its_analog_value_or_a_tap() {
        let mut gamepad = Gamepad::default();
        gamepad.analog_mut().set(RightTrigger2, 0.9);
        gamepad.digital_mut().press(LeftTrigger2);
        gamepad.digital_mut().release(LeftTrigger2);
        let (pressed, _) = read_pads([&gamepad], DEFAULT);
        assert_eq!(
            HashSet::from_iter(pressed),
            HashSet::from([LeftTrigger2, RightTrigger2])
        );
    }

    #[test]
    fn the_deadzones_follow_the_profile() {
        let mut gamepad = Gamepad::default();
        gamepad.analog_mut().set(GamepadAxis::LeftStickY, 0.4);
        gamepad.analog_mut().set(LeftTrigger2, 0.3);
        let read = |gamepad: &Gamepad, profile: &Profile| {
            let (pressed, axes) = read_pads([gamepad], profile);
            let deadzone = profile.move_deadzone();
            (
                pressed,
                stick_walk(axes.left, deadzone),
                stick_move_vector(axes.left, deadzone),
            )
        };
        let (pressed, walk, analog) = read(&gamepad, DEFAULT);
        assert!(pressed.is_empty());
        // Just past the deadzone: slow analog travel without a movement key yet.
        assert_eq!(walk, STILL);
        assert!((analog.unwrap().y + 1.0 / 7.0).abs() < 1e-4);
        let profile = Profile {
            move_deadzone_pct: 60,
            trigger_point_pct: 20,
            ..Profile::DEFAULT
        };
        let (pressed, walk, analog) = read(&gamepad, &profile);
        assert_eq!(pressed, vec![LeftTrigger2]);
        assert_eq!(walk, STILL);
        assert_eq!(analog, None);
        gamepad.analog_mut().set(GamepadAxis::LeftStickY, 0.65);
        let (pressed, walk, _) = read(&gamepad, DEFAULT);
        assert!(pressed.is_empty());
        assert_eq!(walk, FORWARD);
    }

    #[test]
    fn swapped_sticks_trade_places() {
        let axes = Axes {
            left: Vec2::new(0.0, -1.0),
            right: Vec2::new(1.0, 0.0),
        };
        assert_eq!(axes.with_sticks_of(DEFAULT), axes);
        let profile = Profile {
            swap_sticks: true,
            ..Profile::DEFAULT
        };
        let held = axes.with_sticks_of(&profile);
        assert_eq!((held.left, held.right), (axes.right, axes.left));
    }

    #[test]
    fn a_rebound_action_follows_its_button() {
        let mut profile = Profile::DEFAULT;
        profile.bind(PadAction::Jump, DPadDown);
        profile.bind(PadAction::Sneak, LeftTrigger);
        let mut pad = pad_in_world();
        pad.advance([DPadDown], STILL, true);
        assert_eq!(pad.wants(ON_FOOT, &profile).0, [Action::Jump]);
        pad.advance([South, RightThumb], STILL, true);
        assert_eq!(pad.wants(ON_FOOT, &profile).0, [Action::Drop]);
        pad.advance([LeftTrigger], STILL, true);
        assert_eq!(pad.wants(ON_FOOT, &profile).0, [Action::Sneak]);
    }

    #[test]
    fn a_captured_button_does_nothing_until_it_is_let_go() {
        let mut pad = Pad::default();
        pad.advance([], STILL, false);
        assert_eq!(pad.capture(), None);
        pad.advance([], FORWARD, false);
        assert_eq!(pad.capture(), None);

        pad.advance([East], STILL, false);
        assert_eq!(pad.capture(), Some(East));
        assert_eq!(pad.wants(ON_FOOT, DEFAULT), (vec![], false));
        pad.advance([East], STILL, false);
        assert!(!pad.down([East]) && pad.capture().is_none());
        pad.advance([], STILL, false);
        assert!(!pad.released([East]));
        pad.advance([East], STILL, false);
        assert_eq!(pad.wants(ON_FOOT, DEFAULT), (vec![], true));
    }

    #[test]
    fn a_button_held_across_a_screen_change_waits_for_its_release() {
        let mut pad = Pad::default();
        pad.advance([East], STILL, false);
        pad.advance([East], STILL, true);
        assert!(!pad.down([East]) && !pad.just([East]) && !pad.released([East]));
        pad.advance([], STILL, true);
        assert!(!pad.released([East]));
        pad.advance([East], STILL, true);
        assert!(pad.just([East]));
    }

    #[test]
    fn the_stick_carries_across_a_screen_change() {
        let mut pad = Pad::default();
        pad.advance([South], FORWARD, false);
        pad.advance([South], FORWARD, true);
        assert_eq!(pad.wants(ON_FOOT, &Profile::DEFAULT).0, [Action::Forward]);
    }

    #[test]
    fn the_right_stick_click_toggles_sneak_on_foot_and_holds_it_in_flight() {
        let mut pad = pad_in_world();
        pad.advance([RightThumb], STILL, true);
        assert_eq!(pad.wants(ON_FOOT, &Profile::DEFAULT).0, [Action::Sneak]);
        pad.advance([], STILL, true);
        assert_eq!(pad.wants(ON_FOOT, &Profile::DEFAULT).0, [Action::Sneak]);
        pad.advance([RightThumb], STILL, true);
        assert!(pad.wants(ON_FOOT, &Profile::DEFAULT).0.is_empty());

        pad.advance([], STILL, true);
        pad.advance([RightThumb], STILL, true);
        assert_eq!(pad.wants(FLYING, &Profile::DEFAULT).0, [Action::Sneak]);
        pad.advance([], STILL, true);
        assert!(pad.wants(FLYING, &Profile::DEFAULT).0.is_empty());
    }

    #[test]
    fn a_toggled_sneak_ends_with_a_disconnect_or_a_respawn() {
        let mut pad = pad_in_world();
        pad.advance([RightThumb], STILL, true);
        pad.stand_up(true, 0);
        assert_eq!(pad.wants(ON_FOOT, DEFAULT).0, [Action::Sneak]);
        pad.advance([], STILL, true);
        pad.stand_up(false, 0);
        assert!(pad.wants(ON_FOOT, DEFAULT).0.is_empty());

        pad.advance([RightThumb], STILL, true);
        pad.stand_up(true, 0);
        assert_eq!(pad.wants(ON_FOOT, DEFAULT).0, [Action::Sneak]);
        pad.advance([], STILL, true);
        pad.stand_up(true, 1);
        assert!(pad.wants(ON_FOOT, DEFAULT).0.is_empty());

        pad.advance([RightThumb], STILL, true);
        pad.stand_up(true, 1);
        assert_eq!(pad.wants(ON_FOOT, DEFAULT).0, [Action::Sneak]);
        pad.advance([], STILL, true);
        pad.stand_up(true, 1);
        assert_eq!(pad.wants(ON_FOOT, DEFAULT).0, [Action::Sneak]);
    }

    #[test]
    fn the_left_stick_click_sprints_until_the_stick_lets_go() {
        let mut pad = pad_in_world();
        pad.advance([LeftThumb], FORWARD, true);
        assert_eq!(
            pad.wants(ON_FOOT, &Profile::DEFAULT).0,
            [Action::Forward, Action::Sprint]
        );
        pad.advance([], FORWARD, true);
        assert_eq!(
            pad.wants(ON_FOOT, &Profile::DEFAULT).0,
            [Action::Forward, Action::Sprint]
        );
        pad.advance([], STILL, true);
        assert!(pad.wants(ON_FOOT, &Profile::DEFAULT).0.is_empty());
        pad.advance([], FORWARD, true);
        assert_eq!(pad.wants(ON_FOOT, &Profile::DEFAULT).0, [Action::Forward]);
    }

    #[test]
    fn in_a_screen_only_back_reaches_the_keybinds() {
        let mut pad = Pad::default();
        pad.advance([], STILL, false);
        pad.advance([South, North], FORWARD, false);
        assert_eq!(pad.wants(ON_FOOT, DEFAULT), (vec![], false));
        pad.advance([East], STILL, false);
        assert_eq!(pad.wants(ON_FOOT, DEFAULT), (vec![], true));
        pad.advance([East], STILL, false);
        assert_eq!(pad.wants(ON_FOOT, DEFAULT), (vec![], false));
    }

    #[test]
    fn the_pause_button_is_back_and_the_triggers_are_actions() {
        let mut pad = pad_in_world();
        pad.advance([Start, RightTrigger2], STILL, true);
        assert_eq!(pad.wants(ON_FOOT, DEFAULT), (vec![Action::Attack], true));
        pad.advance([Start, LeftTrigger2, DPadDown, DPadLeft], STILL, true);
        assert_eq!(
            pad.wants(ON_FOOT, DEFAULT),
            (vec![Action::Use, Action::PickItem, Action::Drop], false)
        );
    }

    #[test]
    fn the_keybinds_see_an_action_pressed_held_and_released() {
        let mut input = PadInput::default();
        feed(&mut input, &[Action::Attack, Action::Jump], true);
        assert!(input.held.just_pressed(Action::Attack) && input.back);
        feed(&mut input, &[Action::Attack], false);
        assert!(input.held.pressed(Action::Attack) && !input.held.just_pressed(Action::Attack));
        assert!(input.held.just_released(Action::Jump) && !input.back);
        feed(&mut input, &[], false);
        assert!(input.held.just_released(Action::Attack));
        assert!(!input.held.just_released(Action::Jump));
    }

    #[test]
    fn the_cursor_starts_centred_steps_by_a_slot_and_stays_on_screen() {
        let size = Vec2::new(400.0, 200.0);
        let rest = Axes::default();
        let mut pad = Pad::default();
        pad.advance([], STILL, false);
        assert_eq!(pad.point(&rest, size, 0.016, 0.0, DEFAULT), size / 2.0);

        pad.advance([DPadRight], STILL, false);
        let stepped = pad.point(&rest, size, 0.016, 1.0, DEFAULT);
        assert_eq!(stepped, size / 2.0 + Vec2::new(CURSOR_STEP, 0.0));
        pad.advance([DPadRight], STILL, false);
        assert_eq!(pad.point(&rest, size, 0.016, 1.1, DEFAULT), stepped);
        assert_eq!(
            pad.point(&rest, size, 0.016, 1.0 + STEP_REPEAT_DELAY, DEFAULT),
            stepped + Vec2::new(CURSOR_STEP, 0.0)
        );

        let push = Axes {
            left: Vec2::new(1.0, 1.0),
            ..rest
        };
        for _ in 0..600 {
            pad.point(&push, size, 0.016, 5.0, DEFAULT);
        }
        assert_eq!(pad.cursor, Some(size - 1.0));
    }

    #[test]
    fn the_right_stick_scrolls_in_whole_notches() {
        let mut pad = Pad::default();
        let up = Axes {
            right: Vec2::new(0.0, -1.0),
            ..Axes::default()
        };
        let total: f32 = (0..60).map(|_| pad.scroll(&up, 1.0 / 60.0, DEFAULT)).sum();
        assert!((total - SCROLL_NOTCHES_PER_SEC).abs() <= 1.0);
        assert!(total > 0.0);
    }

    #[test]
    fn holding_drop_repeats_and_drops_the_stack_after_a_second() {
        let mut pad = pad_in_world();
        pad.advance([DPadDown], STILL, true);
        let (actions, _) = pad.wants_at(ON_FOOT, &Profile::DEFAULT, 10.0);
        assert!(actions.contains(&Action::Drop));
        assert!(!pad.drop_stack);
        pad.advance([DPadDown], STILL, true);
        let (actions, _) = pad.wants_at(ON_FOOT, &Profile::DEFAULT, 10.3);
        assert!(!actions.contains(&Action::Drop));
        pad.advance([DPadDown], STILL, true);
        let (actions, _) = pad.wants_at(ON_FOOT, &Profile::DEFAULT, 10.36);
        assert!(actions.contains(&Action::Drop));
        assert!(!pad.drop_stack);
        pad.advance([DPadDown], STILL, true);
        let (actions, _) = pad.wants_at(ON_FOOT, &Profile::DEFAULT, 11.01);
        assert!(actions.contains(&Action::Drop));
        assert!(pad.drop_stack);
        pad.advance([], STILL, true);
        let (actions, _) = pad.wants_at(ON_FOOT, &Profile::DEFAULT, 11.02);
        assert!(!actions.contains(&Action::Drop));
        assert!(!pad.drop_stack);
    }

    #[test]
    fn the_bumpers_cycle_the_hotbar_around_its_ends() {
        assert_eq!(hotbar_step(8, 1), 0);
        assert_eq!(hotbar_step(0, -1), 8);
        assert_eq!(hotbar_step(3, 1), 4);
    }

    fn radial_pad() -> (Pad, RadialSettings) {
        let cfg = RadialSettings::default();
        let mut pad = pad_in_world();
        pad.radial_cfg = cfg.clone();
        (pad, cfg)
    }

    #[test]
    fn holding_the_radial_button_aims_and_release_runs_the_slot() {
        let (mut pad, cfg) = radial_pad();
        let now = 10.0;
        pad.advance([DPadRight], STILL, true);
        pad.axes = Axes::default();
        pad.radial_step(DEFAULT, &cfg, now);
        assert!(pad.radial.is_open());
        assert_eq!(pad.wants_at(ON_FOOT, DEFAULT, now).0, vec![]);

        pad.axes = Axes {
            right: Vec2::new(0.0, 1.0),
            left: Vec2::ZERO,
        };
        pad.radial_step(DEFAULT, &cfg, now + 0.10);
        assert_eq!(pad.radial.selected(), Some(4));
        assert_eq!(pad.wants_at(ON_FOOT, DEFAULT, now + 0.10).0, vec![]);

        pad.advance([], STILL, true);
        pad.axes = Axes::default();
        pad.radial_step(DEFAULT, &cfg, now + 0.20);
        let (actions, back) = pad.wants_at(ON_FOOT, DEFAULT, now + 0.20);
        assert_eq!(actions, vec![Action::PlayerList]);
        assert!(!back);
        assert!(!pad.radial.is_open());
    }

    #[test]
    fn the_radial_menu_keeps_the_left_stick_out_of_movement_while_it_aims() {
        let mut cfg = RadialSettings::default();
        cfg.stick = RadialStick::Left;
        let mut pad = pad_in_world();
        pad.radial_cfg = cfg.clone();
        pad.axes = Axes {
            left: Vec2::new(0.0, -1.0),
            right: Vec2::ZERO,
        };
        pad.advance([DPadRight], STILL, true);
        let now = 1.0;
        pad.radial_step(DEFAULT, &cfg, now);
        assert!(pad.radial.is_open());
        assert_eq!(pad.analog_move(DEFAULT), None);
        let (actions, _) = pad.wants_at(ON_FOOT, DEFAULT, now);
        assert!(!actions.contains(&Action::Forward));

        pad.advance([], STILL, true);
        pad.radial_step(DEFAULT, &cfg, now + 0.1);
        assert!(!pad.radial.is_open());
        // The swallow frame after closing still leaves the stick out of movement.
        assert_eq!(pad.analog_move(DEFAULT), None);
        pad.radial_step(DEFAULT, &cfg, now + 0.2);
        let analog = pad.analog_move(DEFAULT).unwrap();
        assert!(analog[0].abs() < 1e-6);
        assert!((analog[1] - 1.0).abs() < 1e-4);
    }

    #[test]
    fn a_right_stick_radial_leaves_the_left_stick_free_to_move() {
        let cfg = RadialSettings::default();
        let mut pad = pad_in_world();
        pad.radial_cfg = cfg.clone();
        pad.advance([DPadRight], FORWARD, true);
        pad.axes = Axes {
            left: Vec2::new(0.0, -1.0),
            right: Vec2::new(0.0, 1.0),
        };
        pad.radial_step(DEFAULT, &cfg, 1.0);
        pad.radial_step(DEFAULT, &cfg, 1.1);
        assert!(pad.radial.is_open());
        let analog = pad.analog_move(DEFAULT).unwrap();
        assert!(analog[1] > 0.99);
        assert!(
            pad.wants_at(ON_FOOT, DEFAULT, 1.1)
                .0
                .contains(&Action::Forward)
        );
    }

    #[test]
    fn radial_east_cancels_without_running_player_list() {
        let (mut pad, cfg) = radial_pad();
        pad.advance([DPadRight], STILL, true);
        pad.radial_step(DEFAULT, &cfg, 1.0);
        pad.axes = Axes {
            right: Vec2::new(0.0, 1.0),
            left: Vec2::ZERO,
        };
        pad.radial_step(DEFAULT, &cfg, 1.10);
        pad.advance([East], STILL, true);
        pad.radial_step(DEFAULT, &cfg, 1.20);
        assert!(!pad.radial.is_open());
        let (actions, _) = pad.wants_at(ON_FOOT, DEFAULT, 1.20);
        assert!(actions.is_empty());
    }

    #[test]
    fn toggle_radial_latches_and_south_commits_without_jumping() {
        let (mut pad, mut cfg) = radial_pad();
        cfg.mode = radial::RadialMode::Toggle;
        pad.radial_cfg = cfg.clone();
        pad.advance([DPadRight], STILL, true);
        pad.radial_step(DEFAULT, &cfg, 2.0);
        pad.advance([], STILL, true);
        pad.radial_step(DEFAULT, &cfg, 2.05);
        assert!(pad.radial.latched());

        pad.axes = Axes {
            right: Vec2::new(0.0, 1.0),
            left: Vec2::ZERO,
        };
        pad.radial_step(DEFAULT, &cfg, 2.10);
        pad.radial_step(DEFAULT, &cfg, 2.30);
        pad.advance([South], STILL, true);
        pad.radial_step(DEFAULT, &cfg, 2.35);
        let (actions, _) = pad.wants_at(ON_FOOT, DEFAULT, 2.35);
        assert_eq!(actions, vec![Action::PlayerList]);
        assert!(!actions.contains(&Action::Jump));
        assert!(!pad.radial.is_open());
    }

    #[test]
    fn radial_hotbar_actions_leave_a_step_for_pad_play() {
        let (mut pad, mut cfg) = radial_pad();
        cfg.pages[0].slots[4] = radial::Slot::Action(radial::RadialAction::HotbarNext);
        pad.radial_cfg = cfg.clone();
        pad.advance([DPadRight], STILL, true);
        pad.radial_step(DEFAULT, &cfg, 4.0);
        pad.axes = Axes {
            right: Vec2::new(0.0, 1.0),
            left: Vec2::ZERO,
        };
        pad.radial_step(DEFAULT, &cfg, 4.10);
        pad.advance([], STILL, true);
        pad.axes = Axes::default();
        pad.radial_step(DEFAULT, &cfg, 4.20);
        let (actions, _) = pad.wants_at(ON_FOOT, DEFAULT, 4.20);
        assert!(actions.is_empty());
        assert_eq!(pad.radial_extra, None);
        assert_eq!(pad.radial_hotbar, 1);
    }

    #[test]
    fn menu_shortcuts_act_on_a_mouse_aimed_slot_only() {
        // Mouse is over an inventory slot, no book under it.
        assert_eq!(
            menu_shortcut(LeftTrigger2, false, false, false, true, true, false, false),
            Some(MenuShortcut::QuickMove)
        );
        assert_eq!(
            menu_shortcut(LeftTrigger, false, false, false, true, true, false, false),
            Some(MenuShortcut::SwapHotbar)
        );
        assert_eq!(
            menu_shortcut(
                GamepadButton::RightTrigger,
                false,
                false,
                false,
                true,
                true,
                false,
                false,
            ),
            Some(MenuShortcut::RightClick)
        );
        // Moving the pad cursor, dragging, holding a mouse button, or pointing
        // at the recipe book never turns a bumper into a slot action.
        assert_eq!(
            menu_shortcut(LeftTrigger2, false, false, false, true, false, false, false),
            None
        );
        assert_eq!(
            menu_shortcut(LeftTrigger2, false, false, false, true, true, true, false),
            None
        );
        assert_eq!(
            menu_shortcut(LeftTrigger2, false, false, false, true, true, false, true),
            None
        );
        assert_eq!(
            menu_shortcut(LeftTrigger2, true, false, true, true, true, false, false),
            None
        );
        assert_eq!(
            menu_shortcut(LeftTrigger2, false, false, false, false, true, false, false),
            None
        );
    }

    #[test]
    fn recipe_book_buttons_flip_pages_and_change_category() {
        // With the book visible and the pad's own cursor (or the mouse over
        // the book), bumpers turn pages and RT moves to the next category.
        assert_eq!(
            menu_shortcut(LeftTrigger, true, false, false, true, false, false, false),
            Some(MenuShortcut::PagePrevious)
        );
        assert_eq!(
            menu_shortcut(
                GamepadButton::RightTrigger,
                true,
                false,
                true,
                true,
                true,
                false,
                false,
            ),
            Some(MenuShortcut::PageNext)
        );
        assert_eq!(
            menu_shortcut(RightTrigger2, true, false, false, true, false, false, false),
            Some(MenuShortcut::NextCategory)
        );
        // Typing a search or aiming at a slot outside the book leaves those
        // keys to the search field and inventory.
        assert_eq!(
            menu_shortcut(LeftTrigger, true, true, false, true, false, false, false),
            None
        );
        assert_eq!(
            menu_shortcut(
                GamepadButton::RightTrigger,
                true,
                false,
                false,
                true,
                true,
                false,
                false,
            ),
            Some(MenuShortcut::RightClick)
        );
    }
}
