//! Horizon's one-click PvP preset (`pvp::apply_preset`, LGPL-3.0-or-later).
//!
//! Turning it on only enables features; it never clears a setting the player already
//! picked. Low fire keeps a non-zero value and only fills in 40% when it was off.
//! Armour HUD and keystrokes are native Torch mods, so enabling them here is the same
//! switch as turning them on in the module list. Torch has no separate effects or FPS
//! mod, so those two Horizon-specific installs are simply absent rather than faked.

use super::GuiOptions;

/// Low fire fills in at 40% only when it was completely off.
pub const LOW_FIRE_PRESET: u32 = 40;

/// Applies the option half of the preset without touching persistent module state.
pub fn apply_to_options(options: &mut GuiOptions) {
    options.crosshair_custom = true;
    if options.low_fire == 0 {
        options.low_fire = LOW_FIRE_PRESET;
    }
    options.toggle_sprint = true;
    options.toggle_sneak = true;
}

/// Applies the whole preset: PvP options plus Torch's built-in HUD mods.
pub fn apply(options: &mut GuiOptions) {
    apply_to_options(options);
    let store = crate::modules::store();
    store.set_enabled(crate::modules::registry::Id::ExtraHud, true);
    store.set_enabled(crate::modules::registry::Id::Keystrokes, true);
    crate::modules::save();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pvp_preset_only_enables_and_keeps_low_fire() {
        let mut defaults = GuiOptions::from_stored(None);
        assert_eq!(defaults.low_fire, 0);
        apply_to_options(&mut defaults);
        assert!(defaults.crosshair_custom);
        assert_eq!(defaults.low_fire, LOW_FIRE_PRESET);
        assert!(defaults.toggle_sprint);
        assert!(defaults.toggle_sneak);
        let json = crate::gui::options_json(&defaults);
        assert_eq!(json["crosshair"].as_bool(), Some(true));
        assert_eq!(json["lowFire"].as_u64(), Some(40));
        assert_eq!(json["toggleSprint"].as_bool(), Some(true));
        assert_eq!(json["toggleSneak"].as_bool(), Some(true));

        let stored = serde_json::json!({"lowFire": 60, "crosshair": false});
        let mut chosen = GuiOptions::from_stored(Some(&stored));
        apply_to_options(&mut chosen);
        assert!(chosen.crosshair_custom);
        assert_eq!(chosen.low_fire, 60);
        assert!(chosen.toggle_sprint && chosen.toggle_sneak);
    }

    #[test]
    fn toggle_sneak_options_parse_and_save() {
        let defaults = GuiOptions::from_stored(None);
        assert!(!defaults.toggle_sneak);
        let stored = serde_json::json!({"toggleSneak": true});
        let parsed = GuiOptions::from_stored(Some(&stored));
        assert!(parsed.toggle_sneak);
        assert_eq!(
            crate::gui::options_json(&parsed)["toggleSneak"].as_bool(),
            Some(true)
        );
    }
}