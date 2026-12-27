use bevy::prelude::*;

use crate::renderer::systems::Shared;

static PUBLISHES: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

pub(crate) fn publishes() -> u32 {
    PUBLISHES.load(std::sync::atomic::Ordering::Relaxed)
}

#[derive(Resource, Default)]
pub struct Intent {
    move_flags: u8,
    move_analog: Option<[f32; 2]>,
    attack_held: bool,
    use_held: bool,
    attack_clicked: bool,
    use_clicked: bool,
    pick_clicked: bool,
    pick_include_data: bool,
}

impl Intent {
    pub fn walk(&mut self, flags: u8) {
        self.move_flags |= flags;
    }

    /// Analog left-stick movement in `[left, forward]` axes. It is only consumed
    /// when no movement hook rewrites the digital direction keys.
    pub fn walk_analog(&mut self, vector: Option<[f32; 2]>) {
        self.move_analog = vector;
    }

    pub fn hold(&mut self, attack: bool, use_item: bool) {
        self.attack_held |= attack;
        self.use_held |= use_item;
    }

    pub fn click(&mut self, attack: bool, use_item: bool) {
        self.attack_clicked |= attack;
        self.use_clicked |= use_item;
    }

    pub fn pick(&mut self, include_data: bool) {
        self.pick_clicked = true;
        self.pick_include_data |= include_data;
    }
}

const MOVE_DIRECTIONS: u8 = crate::session::MOVE_FORWARD
    | crate::session::MOVE_BACK
    | crate::session::MOVE_LEFT
    | crate::session::MOVE_RIGHT;

fn analog_for_publish(sent: u8, published_keys: u8, analog: Option<[f32; 2]>) -> Option<[f32; 2]> {
    analog.filter(|_| (sent & MOVE_DIRECTIONS) == (published_keys & MOVE_DIRECTIONS))
}

pub(crate) fn publish(mut intent: ResMut<Intent>, shared: Res<Shared>) {
    #[cfg(lua_mods)]
    crate::modules::script::note_input(intent.move_flags, intent.attack_held, intent.use_held);
    let mut s = shared.0.lock().unwrap();
    s.hand_move_keys = intent.move_flags;
    s.move_keys = intent.move_flags;
    if crate::modules::hooks::shapes_movement() {
        s.move_keys = crate::modules::hooks::move_flags(&s, s.move_keys);
    }
    s.move_analog = analog_for_publish(intent.move_flags, s.move_keys, intent.move_analog);
    s.move_flags = crate::modules::hooks::script_flags(s.move_keys);
    s.session.attack_held = intent.attack_held;
    s.session.use_held = intent.use_held;
    s.session.attack_clicked |= intent.attack_clicked;
    s.session.use_clicked |= intent.use_clicked;
    if intent.pick_clicked {
        s.session.pick_clicked = true;
        s.session.pick_include_data = intent.pick_include_data;
    }
    PUBLISHES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    drop(s);
    *intent = Intent::default();
}

pub(crate) fn release_on_suspend(
    mut lifecycle: bevy::ecs::message::MessageReader<bevy::window::AppLifecycle>,
    shared: Res<Shared>,
) {
    if lifecycle
        .read()
        .any(|e| *e == bevy::window::AppLifecycle::Suspended)
    {
        let mut s = shared.0.lock().unwrap();
        s.move_flags = 0;
        s.move_keys = 0;
        s.hand_move_keys = 0;
        s.move_analog = None;
        s.session.attack_held = false;
        s.session.use_held = false;
    }
}

#[cfg(test)]
mod tests {
    use super::{Intent, analog_for_publish};
    use crate::session::{MOVE_BACK, MOVE_FORWARD, MOVE_JUMP};

    #[test]
    fn gamepad_analog_stays_separate_from_keyboard_flags_and_is_dropped_on_hook_rewrite() {
        let mut intent = Intent::default();
        intent.walk(MOVE_FORWARD);
        intent.walk_analog(Some([0.0, 0.5]));
        assert_eq!(intent.move_flags, MOVE_FORWARD);
        assert_eq!(intent.move_analog, Some([0.0, 0.5]));
        assert_eq!(
            analog_for_publish(intent.move_flags, intent.move_flags, intent.move_analog),
            Some([0.0, 0.5])
        );
        // A hook that adds jump keeps the stick vector, but one that changes direction drops it.
        assert_eq!(
            analog_for_publish(intent.move_flags, MOVE_FORWARD | MOVE_JUMP, intent.move_analog),
            Some([0.0, 0.5])
        );
        assert_eq!(
            analog_for_publish(intent.move_flags, MOVE_BACK, intent.move_analog),
            None
        );

        let mut keyboard = Intent::default();
        keyboard.walk(MOVE_FORWARD);
        assert_eq!(keyboard.move_analog, None);
        assert_eq!(
            analog_for_publish(keyboard.move_flags, keyboard.move_flags, keyboard.move_analog),
            None
        );
    }
}
