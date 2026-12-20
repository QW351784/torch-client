const MATERIAL_COLORS: [u32; 62] = [
    0x000000, 0x7FB238, 0xF7E9A3, 0xC7C7C7, 0xFF0000, 0xA0A0FF, 0xA7A7A7, 0x007C00, 0xFFFFFF,
    0xA4A8B8, 0x976D4D, 0x707070, 0x4040FF, 0x8F7748, 0xFFFCF5, 0xD87F33, 0xB24CD8, 0x6699D8,
    0xE5E533, 0x7FCC19, 0xF27FA5, 0x4C4C4C, 0x999999, 0x4C7F99, 0x7F3FB2, 0x334CB2, 0x664C33,
    0x667F33, 0x993333, 0x191919, 0xFAEE4D, 0x5CDBD5, 0x4A80FF, 0x00D93A, 0x815631, 0x700200,
    0xD1B1A1, 0x9F5224, 0x95576C, 0x706C8A, 0xBA8524, 0x677535, 0xA04D4E, 0x392923, 0x876B62,
    0x575C5C, 0x7A4958, 0x4C3E5C, 0x4C3223, 0x4C522A, 0x8E3C2E, 0x251610, 0xBD3031, 0x943F61,
    0x5C191D, 0x167E86, 0x3A8E8C, 0x562C3E, 0x14B485, 0x646464, 0xD8AF93, 0x7FA796,
];

const BRIGHTNESS: [u32; 4] = [180, 220, 255, 135];

pub const fn rgba_from_packed_id(packed: u8) -> [u8; 4] {
    let material = (packed >> 2) as usize;
    if material == 0 || material >= MATERIAL_COLORS.len() {
        return [0, 0, 0, 0];
    }
    let color = MATERIAL_COLORS[material];
    let scale = BRIGHTNESS[(packed & 3) as usize];
    const fn channel(color: u32, shift: u32, scale: u32) -> u8 {
        (((color >> shift) & 0xff) * scale / 255) as u8
    }
    [
        channel(color, 16, scale),
        channel(color, 8, scale),
        channel(color, 0, scale),
        255,
    ]
}

/// The vanilla `MapColor` id for a block name, or 0 for blocks maps leave out.
/// Mirrors the top-face colour a vanilla map item paints, including the
/// `DyeColor` and wood/plant families.
pub fn block_map_color(id: &str) -> u8 {
    let id = id.rsplit(':').next().unwrap_or(id);
    if let Some(color) = explicit_block_color(id) {
        return color;
    }
    for suffix in [
        "_glazed_terracotta",
        "_concrete_powder",
        "_concrete",
        "_wool",
        "_carpet",
        "_stained_glass",
    ] {
        if let Some(dye) = id
            .strip_suffix(suffix)
            .and_then(crate::util::dye::id_by_name)
        {
            return if dye == 0 { 8 } else { 14 + dye as u8 };
        }
    }
    if let Some(dye) = id
        .strip_suffix("_terracotta")
        .and_then(crate::util::dye::id_by_name)
    {
        return 36 + dye as u8;
    }
    if id.starts_with("crimson_") {
        return if id.ends_with("hyphae") {
            54
        } else if id == "crimson_nylium" {
            52
        } else if id == "crimson_wart_block" {
            28
        } else {
            53
        };
    }
    if id.starts_with("warped_") {
        return if id.ends_with("hyphae") {
            57
        } else if id == "warped_nylium" {
            55
        } else if id == "warped_wart_block" {
            58
        } else {
            56
        };
    }
    if is_plant(id) {
        return 7;
    }
    if is_wood(id) {
        return 13;
    }
    if id.contains("copper") {
        return if id.contains("oxidized") { 27 } else { 15 };
    }
    if id.contains("deepslate") {
        return 59;
    }
    if id.contains("ore") {
        return 11;
    }
    if id.contains("glass") {
        return 0;
    }
    11
}

fn explicit_block_color(id: &str) -> Option<u8> {
    let color = match id {
        "air" | "cave_air" | "void_air" | "barrier" | "light" | "structure_void"
        | "moving_piston" | "glass" | "glass_pane" | "tinted_glass" | "nether_portal"
        | "end_portal" | "end_gateway" | "end_portal_frame" => 0,
        "grass_block" | "moss_block" | "moss_carpet" => 1,
        "sand"
        | "suspicious_sand"
        | "sandstone"
        | "cut_sandstone"
        | "chiseled_sandstone"
        | "smooth_sandstone"
        | "red_sandstone"
        | "cut_red_sandstone"
        | "chiseled_red_sandstone"
        | "smooth_red_sandstone"
        | "end_stone"
        | "end_stone_bricks" => 2,
        "red_sand" => 15,
        "lava" | "magma_block" | "fire" | "soul_fire" => 4,
        "ice" | "packed_ice" | "blue_ice" | "frosted_ice" => 5,
        "iron_block" | "anvil" | "chipped_anvil" | "damaged_anvil" | "iron_bars" | "hopper"
        | "rail" | "powered_rail" | "detector_rail" | "activator_rail" | "stonecutter"
        | "grindstone" | "bell" | "lodestone" => 6,
        "water" | "bubble_column" | "kelp" | "kelp_plant" | "seagrass" | "tall_seagrass" => 12,
        "snow" | "snow_block" | "powder_snow" => 8,
        "clay" | "terracotta" => 9,
        "dirt"
        | "coarse_dirt"
        | "rooted_dirt"
        | "farmland"
        | "dirt_path"
        | "mud"
        | "packed_mud"
        | "muddy_mangrove_roots" => 10,
        "podzol" | "mycelium" => 34,
        "obsidian"
        | "bedrock"
        | "coal_block"
        | "blackstone"
        | "gilded_blackstone"
        | "polished_blackstone"
        | "polished_blackstone_bricks"
        | "cracked_polished_blackstone_bricks"
        | "chiseled_polished_blackstone"
        | "end_stone_brick_stairs" => 29,
        "deepslate"
        | "cobbled_deepslate"
        | "polished_deepslate"
        | "deepslate_bricks"
        | "cracked_deepslate_bricks"
        | "deepslate_tiles"
        | "cracked_deepslate_tiles"
        | "chiseled_deepslate"
        | "reinforced_deepslate" => 59,
        "quartz_block"
        | "smooth_quartz"
        | "quartz_pillar"
        | "chiseled_quartz_block"
        | "quartz_bricks"
        | "calcite"
        | "diorite"
        | "polished_diorite"
        | "dripstone_block"
        | "pointed_dripstone" => 14,
        "hay_block" | "sponge" | "wet_sponge" | "honey_block" | "honeycomb_block" | "pumpkin"
        | "carved_pumpkin" | "jack_o_lantern" | "bamboo_block" => 18,
        "slime_block" | "melon" | "melony_pumpkin" => 19,
        "smooth_basalt" | "basalt" | "polished_basalt" => 21,
        "soul_sand" | "soul_soil" | "brown_mushroom_block" | "brown_mushroom" => 26,
        "cactus" | "bamboo" | "bamboo_sapling" | "sugar_cane" | "melon_stem" => 27,
        "redstone_block" | "redstone_lamp" | "tnt" | "red_mushroom_block" | "red_mushroom"
        | "red_nether_bricks" | "nether_wart_block" => 28,
        "gold_block" | "raw_gold_block" | "glowstone" | "shroomlight" | "ochre_froglight"
        | "nether_gold_ore" => 30,
        "diamond_block" => 31,
        "lapis_block" | "lapis_ore" | "deepslate_lapis_ore" => 32,
        "emerald_block" | "emerald_ore" | "deepslate_emerald_ore" | "beacon" => 33,
        "netherrack"
        | "nether_bricks"
        | "cracked_nether_bricks"
        | "chiseled_nether_bricks"
        | "nether_quartz_ore" => 35,
        "crying_obsidian"
        | "respawn_anchor"
        | "purpur_block"
        | "purpur_pillar"
        | "purpur_stairs"
        | "purpur_slab"
        | "end_rod"
        | "chorus_plant"
        | "chorus_flower"
        | "popped_chorus_fruit" => 24,
        "raw_iron_block" | "raw_copper_block" => 60,
        "sculk"
        | "sculk_catalyst"
        | "sculk_shrieker"
        | "sculk_sensor"
        | "calibrated_sculk_sensor"
        | "glow_lichen" => 61,
        "crimson_nylium" => 52,
        "warped_nylium" => 55,
        _ => return None,
    };
    Some(color)
}

fn is_plant(id: &str) -> bool {
    const PLANTS: [&str; 46] = [
        "short_grass",
        "tall_grass",
        "fern",
        "large_fern",
        "dandelion",
        "poppy",
        "blue_orchid",
        "allium",
        "azure_bluet",
        "red_tulip",
        "orange_tulip",
        "white_tulip",
        "pink_tulip",
        "oxeye_daisy",
        "cornflower",
        "lily_of_the_valley",
        "sunflower",
        "lilac",
        "rose_bush",
        "peony",
        "torchflower",
        "closed_eyeblossom",
        "open_eyeblossom",
        "pink_petals",
        "wildflowers",
        "lily_pad",
        "vine",
        "sweet_berry_bush",
        "cave_vines",
        "cave_vines_plant",
        "hanging_roots",
        "spore_blossom",
        "big_dripleaf",
        "small_dripleaf",
        "big_dripleaf_stem",
        "azalea",
        "flowering_azalea",
        "mangrove_propagule",
        "crimson_roots",
        "warped_roots",
        "nether_sprouts",
        "weeping_vines",
        "twisting_vines",
        "sculk_vein",
        "dead_bush",
        "moss_carpet",
    ];
    PLANTS.contains(&id)
        || id.ends_with("_leaves")
        || id.ends_with("_sapling")
        || id.ends_with("_tulip")
        || id.ends_with("_propagule")
}

fn is_wood(id: &str) -> bool {
    const WOODS: [&str; 10] = [
        "oak", "spruce", "birch", "jungle", "acacia", "dark_oak", "mangrove", "cherry", "pale_oak",
        "bamboo",
    ];
    const PIECES: [&str; 12] = [
        "crafting_table",
        "chest",
        "trapped_chest",
        "ender_chest",
        "barrel",
        "lectern",
        "composter",
        "beehive",
        "bookshelf",
        "chiseled_bookshelf",
        "ladder",
        "scaffolding",
    ];
    if PIECES.contains(&id) {
        return true;
    }
    let wooden = WOODS.iter().any(|wood| {
        id == *wood
            || (id.starts_with(wood)
                && id.as_bytes().get(wood.len()) == Some(&b'_')
                && !id.ends_with("_leaves")
                && !id.ends_with("_sapling")
                && !id.ends_with("_propagule"))
    });
    wooden
        || id.ends_with("_planks")
        || id.ends_with("_log")
        || id.ends_with("_wood")
        || id.ends_with("_fence")
        || id.ends_with("_fence_gate")
        || id.ends_with("_door")
        || id.ends_with("_trapdoor")
        || id.ends_with("_stairs")
        || id.ends_with("_slab")
        || id.ends_with("_sign")
        || id.ends_with("_hanging_sign")
        || id.ends_with("_button")
        || id.ends_with("_pressure_plate")
}

pub const PACKED_RGBA: [[u8; 4]; 256] = {
    let mut table = [[0u8; 4]; 256];
    let mut packed = 0;
    while packed < 256 {
        table[packed] = rgba_from_packed_id(packed as u8);
        packed += 1;
    }
    table
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_table_matches_vanilla() {
        assert_eq!(MATERIAL_COLORS.len(), 62);
        assert_eq!(MATERIAL_COLORS[1], 8368696);
        assert_eq!(MATERIAL_COLORS[61], 8365974);
        assert_eq!(BRIGHTNESS, [180, 220, 255, 135]);
    }

    #[test]
    fn grass_scales_by_brightness() {
        assert_eq!(rgba_from_packed_id(4), [89, 125, 39, 255]);
        assert_eq!(rgba_from_packed_id(5), [109, 153, 48, 255]);
        assert_eq!(rgba_from_packed_id(6), [127, 178, 56, 255]);
        assert_eq!(rgba_from_packed_id(7), [67, 94, 29, 255]);
    }

    #[test]
    fn unexplored_is_transparent() {
        for shade in 0..4 {
            assert_eq!(rgba_from_packed_id(shade), [0, 0, 0, 0]);
        }
        assert_eq!(rgba_from_packed_id(63 << 2), [0, 0, 0, 0]);
    }

    #[test]
    fn table_matches_the_function() {
        for packed in 0..=255u8 {
            assert_eq!(
                PACKED_RGBA[packed as usize],
                rgba_from_packed_id(packed),
                "packed {packed}"
            );
        }
    }
}
