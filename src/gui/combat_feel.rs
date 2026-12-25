//! Horizon's Combat feel options (`pvp::Combat`, LGPL-3.0-or-later).
//!
//! Legacy (1.8.9) only changes how fights look and sound on this client: it never
//! changes the packets sent to a server. 1.8.9 had no attack indicator, no sweep or
//! damage-heart particles, and (with 1.8 hit sounds) none of the `entity.player.attack.*`
//! sounds 1.9 added; hurt sounds and crit particles stay.

use azalea::entity::particle::Particle;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CombatFeel {
    #[default]
    Modern,
    Legacy,
}

impl CombatFeel {
    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "modern" => Some(Self::Modern),
            "legacy" => Some(Self::Legacy),
            _ => None,
        }
    }

    pub const fn name(self) -> &'static str {
        match self {
            Self::Modern => "modern",
            Self::Legacy => "legacy",
        }
    }

    pub const fn is_legacy(self) -> bool {
        matches!(self, Self::Legacy)
    }

    pub const fn next(self) -> Self {
        match self {
            Self::Modern => Self::Legacy,
            Self::Legacy => Self::Modern,
        }
    }
}

/// The attack indicator is hidden under Legacy unless its own switch keeps it.
pub const fn shows_attack_indicator(feel: CombatFeel, indicator: bool) -> bool {
    !feel.is_legacy() || indicator
}

/// Under Legacy with 1.8 hit sounds, the whole `entity.player.attack.*` family is muted.
/// Hurt sounds and every other sound stay.
pub fn mutes_attack_sound(legacy: bool, sounds: bool, name: &str) -> bool {
    let name = name.strip_prefix("minecraft:").unwrap_or(name);
    legacy && sounds && name.starts_with("entity.player.attack.")
}

/// Union of Legacy (1.8) and 26.3 particle types.
pub fn hides_combat_particle(legacy: bool, particle: &Particle) -> bool {
    legacy && matches!(particle, Particle::SweepAttack | Particle::DamageIndicator)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn combat_feel_names_round_trip() {
        for feel in [CombatFeel::Modern, CombatFeel::Legacy] {
            assert_eq!(CombatFeel::from_name(feel.name()), Some(feel));
        }
        assert_eq!(CombatFeel::from_name("other"), None);
        assert_eq!(CombatFeel::default(), CombatFeel::Modern);
    }

    #[test]
    fn legacy_leaves_out_what_1_9_added_to_a_hit() {
        for name in [
            "minecraft:entity.player.attack.strong",
            "entity.player.attack.sweep",
            "minecraft:entity.player.attack.nodamage",
        ] {
            assert!(mutes_attack_sound(true, true, name), "{name}");
            assert!(!mutes_attack_sound(true, false, name));
            assert!(!mutes_attack_sound(false, true, name));
        }
        assert!(!mutes_attack_sound(true, true, "minecraft:entity.player.hurt"));
        assert!(hides_combat_particle(true, &Particle::SweepAttack));
        assert!(hides_combat_particle(true, &Particle::DamageIndicator));
        assert!(!hides_combat_particle(true, &Particle::Crit));
        assert!(!hides_combat_particle(true, &Particle::EnchantedHit));
        assert!(!hides_combat_particle(false, &Particle::SweepAttack));
    }

    #[test]
    fn legacy_hides_attack_indicator_unless_kept() {
        assert!(shows_attack_indicator(CombatFeel::Modern, false));
        assert!(!shows_attack_indicator(CombatFeel::Legacy, false));
        assert!(shows_attack_indicator(CombatFeel::Legacy, true));
    }
}