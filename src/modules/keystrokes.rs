//! Keystrokes HUD: WASD, Space and mouse buttons with clicks per second.
//! Straight port of the native Keystrokes mod present in Horizon.

use std::sync::Mutex;

use super::registry::{Id, keystrokes as setting};
use super::store;
use crate::gui::Snapshot;
use crate::gui::painter::Painter;
use bevy::input::ButtonInput;
use bevy::input::keyboard::KeyCode;
use bevy::input::mouse::MouseButton;

pub const WIDTH: f32 = 76.0;
pub const HEIGHT: f32 = 72.0;

const KEY: f32 = 24.0;
const GAP: f32 = 2.0;
const ROW: f32 = 16.0;
const SPACE_ROW: f32 = 12.0;
const MOUSE_ROW: f32 = 22.0;

const BG_UP: u32 = 0x7000_0000;
const BG_DOWN: u32 = 0xE6FF_FFFF;
const FG_UP: u32 = 0xFF_FFFF;
const FG_DOWN: u32 = 0x10_1010;

#[derive(Default)]
struct State {
    w: bool,
    a: bool,
    s: bool,
    d: bool,
    space: bool,
    left: bool,
    right: bool,
    left_clicks: Vec<f32>,
    right_clicks: Vec<f32>,
}

impl State {
    fn prune(&mut self, now: f32) {
        self.left_clicks.retain(|t| now - *t < 1.0);
        self.right_clicks.retain(|t| now - *t < 1.0);
    }
}

static STATE: Mutex<Option<State>> = Mutex::new(None);

/// Record the current frame's keyboard and mouse state for the HUD panel.
/// Clicks only count while playing with no screen open, as Horizon's CPS widgets do.
pub fn update(
    keys: &ButtonInput<KeyCode>,
    buttons: &ButtonInput<MouseButton>,
    now: f32,
    playing: bool,
) {
    let mut guard = STATE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let st = guard.get_or_insert_with(State::default);
    st.w = keys.pressed(KeyCode::KeyW);
    st.a = keys.pressed(KeyCode::KeyA);
    st.s = keys.pressed(KeyCode::KeyS);
    st.d = keys.pressed(KeyCode::KeyD);
    st.space = keys.pressed(KeyCode::Space);
    st.left = buttons.pressed(MouseButton::Left);
    st.right = buttons.pressed(MouseButton::Right);
    if playing {
        if buttons.just_pressed(MouseButton::Left) {
            st.left_clicks.push(now);
        }
        if buttons.just_pressed(MouseButton::Right) {
            st.right_clicks.push(now);
        }
    }
    st.prune(now);
}

/// Left and right clicks in the last second, shared with ExtraHud's CPS widget.
pub fn click_rates() -> (u32, u32) {
    let mut guard = STATE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let st = guard.get_or_insert_with(State::default);
    (st.left_clicks.len() as u32, st.right_clicks.len() as u32)
}

fn draw_key(p: &mut Painter, x: f32, y: f32, w: f32, h: f32, label: &str, pressed: bool) {
    let (bg, fg) = if pressed {
        (BG_DOWN, FG_DOWN)
    } else {
        (BG_UP, FG_UP)
    };
    p.fill(x, y, w, h, bg);
    let tw = p.atlas.font.width_str(label);
    let tx = x + ((w - tw) / 2.0).floor();
    let ty = y + ((h - crate::text::LINE_HEIGHT) / 2.0).floor();
    p.text_plain(label, tx, ty, fg, true);
}

pub fn draw(p: &mut Painter, _snap: &Snapshot) {
    let (w, a, s, d, space, left, right, lcps, rcps) = {
        let mut guard = STATE
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let st = guard.get_or_insert_with(State::default);
        (
            st.w,
            st.a,
            st.s,
            st.d,
            st.space,
            st.left,
            st.right,
            st.left_clicks.len(),
            st.right_clicks.len(),
        )
    };
    let show_cps = store().enabled(Id::Keystrokes) && store().flag(setting::CPS);

    let mid = (WIDTH - KEY) / 2.0;
    draw_key(p, mid, 0.0, KEY, ROW, "W", w);
    draw_key(p, 0.0, ROW + GAP, KEY, ROW, "A", a);
    draw_key(p, KEY + GAP, ROW + GAP, KEY, ROW, "S", s);
    draw_key(p, 2.0 * (KEY + GAP), ROW + GAP, KEY, ROW, "D", d);

    let space_y = 2.0 * (ROW + GAP);
    draw_key(p, 0.0, space_y, WIDTH, SPACE_ROW, "Space", space);

    let mouse_y = space_y + SPACE_ROW + GAP;
    let half = (WIDTH - GAP) / 2.0;
    let lmb = if show_cps {
        format!("LMB {lcps}")
    } else {
        "LMB".to_string()
    };
    let rmb = if show_cps {
        format!("RMB {rcps}")
    } else {
        "RMB".to_string()
    };
    draw_key(p, 0.0, mouse_y, half, MOUSE_ROW, &lmb, left);
    draw_key(p, half + GAP, mouse_y, half, MOUSE_ROW, &rmb, right);
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tracks_keys_and_click_rate() {
        let mut keys = ButtonInput::<KeyCode>::default();
        keys.press(KeyCode::KeyW);
        keys.press(KeyCode::Space);
        let mut buttons = ButtonInput::<MouseButton>::default();
        buttons.press(MouseButton::Left);
        update(&keys, &buttons, 10.0, true);
        {
            let guard = STATE.lock().unwrap();
            let st = guard.as_ref().unwrap();
            assert!(st.w && st.space && !st.s && st.left && !st.right);
            assert_eq!(st.left_clicks.len(), 1);
            assert_eq!(st.right_clicks.len(), 0);
        }
        // Half a second later: still recent. Bevy clears just-pressed each frame.
        buttons.clear();
        update(&keys, &buttons, 10.5, true);
        assert_eq!(STATE.lock().unwrap().as_ref().unwrap().left_clicks.len(), 1);
        // More than a second later without new clicks: pruned.
        update(
            &ButtonInput::<KeyCode>::default(),
            &ButtonInput::<MouseButton>::default(),
            11.5,
            true,
        );
        let guard = STATE.lock().unwrap();
        let st = guard.as_ref().unwrap();
        assert!(!st.w && !st.left);
        assert!(st.left_clicks.is_empty());
        drop(guard);

        // A click with a screen open is not counted.
        let mut buttons = ButtonInput::<MouseButton>::default();
        buttons.press(MouseButton::Left);
        update(&ButtonInput::<KeyCode>::default(), &buttons, 12.0, false);
        assert_eq!(click_rates(), (0, 0));
        // A click while playing is counted and pruned after one second.
        buttons.clear();
        buttons.press(MouseButton::Right);
        update(&ButtonInput::<KeyCode>::default(), &buttons, 12.1, true);
        assert_eq!(click_rates(), (0, 1));
        update(
            &ButtonInput::<KeyCode>::default(),
            &ButtonInput::<MouseButton>::default(),
            13.2,
            true,
        );
        assert_eq!(click_rates(), (0, 0));
    }
}
