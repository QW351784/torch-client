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

/// Puts every PvP, combat, crosshair and HUD-colour option back to vanilla's default,
/// leaving unrelated settings alone. The dedicated `PvP & HUD` settings page uses it.
pub fn reset_to_vanilla(options: &mut GuiOptions) {
    let defaults = GuiOptions::from_stored(None);
    options.clear_water = defaults.clear_water;
    options.clear_lava = defaults.clear_lava;
    options.numeric_enchantments = defaults.numeric_enchantments;
    options.low_fire = defaults.low_fire;
    options.shield_size = defaults.shield_size;
    options.totem_size = defaults.totem_size;
    options.view_time = defaults.view_time;
    options.view_weather = defaults.view_weather;
    options.crosshair_custom = defaults.crosshair_custom;
    options.crosshair_shape = defaults.crosshair_shape;
    options.crosshair_size = defaults.crosshair_size;
    options.crosshair_gap = defaults.crosshair_gap;
    options.crosshair_thickness = defaults.crosshair_thickness;
    options.crosshair_colour = defaults.crosshair_colour;
    options.crosshair_outline = defaults.crosshair_outline;
    options.crosshair_dot = defaults.crosshair_dot;
    options.crosshair_hover = defaults.crosshair_hover;
    options.outline_custom = defaults.outline_custom;
    options.outline_colour = defaults.outline_colour;
    options.outline_opacity = defaults.outline_opacity;
    options.outline_thickness = defaults.outline_thickness;
    options.outline_fill = defaults.outline_fill;
    options.hit_custom = defaults.hit_custom;
    options.hit_colour = defaults.hit_colour;
    options.hit_opacity = defaults.hit_opacity;
    options.glint_colour = defaults.glint_colour;
    options.combat_feel = defaults.combat_feel;
    options.combat_indicator = defaults.combat_indicator;
    options.combat_sounds = defaults.combat_sounds;
    options.combat_rules = defaults.combat_rules;
}

/// Applies the whole preset: PvP options plus Torch's built-in HUD mods.
pub fn apply(options: &mut GuiOptions) {
    apply_to_options(options);
    let store = crate::modules::store();
    store.set_enabled(crate::modules::registry::Id::ExtraHud, true);
    store.set_enabled(crate::modules::registry::Id::Keystrokes, true);
    crate::modules::save();
}

/// Resets the PvP & HUD options and turns off the two HUD mods the preset owns.
pub fn reset(options: &mut GuiOptions) {
    reset_to_vanilla(options);
    let store = crate::modules::store();
    store.set_enabled(crate::modules::registry::Id::ExtraHud, false);
    store.set_enabled(crate::modules::registry::Id::Keystrokes, false);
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
    fn reset_pvp_hud_restores_defaults_and_keeps_unrelated_settings() {
        let mut options = GuiOptions::from_stored(None);
        apply_to_options(&mut options);
        options.clear_water = true;
        options.low_fire = 80;
        options.shield_size = 150;
        options.view_weather = crate::gui::ViewWeather::Clear;
        options.combat_feel = crate::gui::combat_feel::CombatFeel::Legacy;
        options.combat_rules = true;
        options.crosshair_dot = true;
        options.hit_opacity = 90;
        options.lod_flat_light_chunks = 12;
        reset_to_vanilla(&mut options);
        let defaults = GuiOptions::from_stored(None);
        assert_eq!(options.clear_water, defaults.clear_water);
        assert_eq!(options.low_fire, defaults.low_fire);
        assert_eq!(options.shield_size, defaults.shield_size);
        assert_eq!(options.view_weather, defaults.view_weather);
        assert_eq!(options.combat_feel, defaults.combat_feel);
        assert_eq!(options.combat_rules, defaults.combat_rules);
        assert_eq!(options.crosshair_dot, defaults.crosshair_dot);
        assert_eq!(options.hit_opacity, defaults.hit_opacity);
        assert_eq!(options.crosshair_custom, defaults.crosshair_custom);
        assert_eq!(options.lod_flat_light_chunks, 12);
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