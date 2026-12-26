//! Rust port of `tools/gen_legacy_blocks.py`.
//! Generates `mods/litematica/legacy_blocks.lua` from a vanilla
//! `BlockStateData.java` source tree.

use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::path::PathBuf;

const FILTER_ME: &str = "%%FILTER_ME%%";

const RENAMES: &[&[(&str, &str)]] = &[
    &[("minecraft:purple_shulker_box", "minecraft:shulker_box")],
    &[("minecraft:flowing_water", "minecraft:water"), ("minecraft:flowing_lava", "minecraft:lava")],
    &[("minecraft:melon_block", "minecraft:melon")],
    &[
        ("minecraft:portal", "minecraft:nether_portal"),
        ("minecraft:oak_bark", "minecraft:oak_wood"),
        ("minecraft:spruce_bark", "minecraft:spruce_wood"),
        ("minecraft:birch_bark", "minecraft:birch_wood"),
        ("minecraft:jungle_bark", "minecraft:jungle_wood"),
        ("minecraft:acacia_bark", "minecraft:acacia_wood"),
        ("minecraft:dark_oak_bark", "minecraft:dark_oak_wood"),
        ("minecraft:mob_spawner", "minecraft:spawner"),
    ],
    &[
        ("minecraft:stone_slab", "minecraft:smooth_stone_slab"),
        ("minecraft:sign", "minecraft:oak_sign"),
        ("minecraft:wall_sign", "minecraft:oak_wall_sign"),
    ],
    &[("minecraft:grass_path", "minecraft:dirt_path")],
    &[("minecraft:grass", "minecraft:short_grass")],
    &[("minecraft:chain", "minecraft:iron_chain")],
];

const LEAVES: &[&str] = &[
    "minecraft:oak_leaves",
    "minecraft:spruce_leaves",
    "minecraft:birch_leaves",
    "minecraft:jungle_leaves",
    "minecraft:acacia_leaves",
    "minecraft:dark_oak_leaves",
];

const WALLS: &[&str] = &["minecraft:cobblestone_wall", "minecraft:mossy_cobblestone_wall"];

fn root() -> PathBuf {
    env::var_os("TORCH_ROOT")
        .map(PathBuf::from)
        .unwrap_or_else(|| env::current_dir().unwrap_or_else(|_| PathBuf::from(".")))
}

fn is_py_space(c: char) -> bool {
    c.is_whitespace() || ('\u{1c}'..='\u{1f}').contains(&c)
}

fn strings(args: &str) -> Vec<String> {
    let chars: Vec<char> = args.chars().collect();
    let mut out = Vec::new();
    let mut i = 0usize;
    while i < chars.len() {
        if chars[i] == '"' {
            let start = i + 1;
            let mut j = start;
            while j < chars.len() && chars[j] != '"' {
                j += 1;
            }
            if j >= chars.len() {
                break;
            }
            out.push(chars[start..j].iter().collect());
            i = j + 1;
        } else {
            i += 1;
        }
    }
    out
}

fn pairs(args: &str) -> Result<BTreeMap<String, String>, String> {
    let s = strings(args);
    if s.len() % 2 != 0 {
        return Err(format!("odd Map.of arguments: {args}"));
    }
    let mut out = BTreeMap::new();
    let mut i = 0usize;
    while i + 1 < s.len() {
        out.insert(s[i].clone(), s[i + 1].clone());
        i += 2;
    }
    Ok(out)
}

fn upgrade(name: &str, props: &mut BTreeMap<String, String>) -> String {
    let mut name = name.to_string();
    for table in RENAMES {
        for (from, to) in *table {
            if name == *from {
                name = (*to).to_string();
            }
        }
    }
    if LEAVES.contains(&name.as_str()) {
        let persistent = props.remove("decayable").unwrap_or_default() == "false";
        props.remove("check_decay");
        props.insert("persistent".to_string(), if persistent { "true" } else { "false" }.to_string());
        props.insert("distance".to_string(), "7".to_string());
    }
    if WALLS.contains(&name.as_str()) {
        for side in ["east", "west", "north", "south"] {
            if let Some(v) = props.get(side).cloned() {
                props.insert(side.to_string(), if v == "true" { "low" } else { "none" }.to_string());
            }
        }
    }
    if name == "minecraft:redstone_wire" {
        let get = |k: &str| props.get(k).map(|s| s.as_str()).unwrap_or("none").to_string();
        let e = get("east");
        let w = get("west");
        let n = get("north");
        let s = get("south");
        let on = |v: &str| v != "none";
        let ew = on(&e) || on(&w);
        let ns = on(&n) || on(&s);
        props.insert("east".to_string(), if !on(&e) && !ns { "side".to_string() } else { e });
        props.insert("west".to_string(), if !on(&w) && !ns { "side".to_string() } else { w });
        props.insert("north".to_string(), if !on(&n) && !ew { "side".to_string() } else { n });
        props.insert("south".to_string(), if !on(&s) && !ew { "side".to_string() } else { s });
    }
    if name == "minecraft:cauldron" {
        if props.get("level").map(|s| s.as_str()).unwrap_or("0") == "0" {
            props.clear();
        } else {
            name = "minecraft:water_cauldron".to_string();
        }
    }
    name
}

fn state(name: &str, props: &BTreeMap<String, String>) -> String {
    if props.is_empty() {
        return name.to_string();
    }
    let body: Vec<String> = props.iter().map(|(k, v)| format!("{k}={v}")).collect();
    format!("{name}[{}]", body.join(","))
}

fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

fn main() {
    if let Err(e) = run() {
        eprintln!("{e}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), String> {
    let root = root();
    let src_path = root.join("reference/minecraft-26.3/net/minecraft/util/datafix/fixes/BlockStateData.java");
    let text = fs::read_to_string(&src_path).map_err(|e| e.to_string())?;

    let mut consts: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
    let needle = "Map<String, String> ";
    let mut search = 0usize;
    while let Some(rel) = text[search..].find(needle) {
        let start = search + rel;
        let mut p = start + needle.len();
        let name_start = p;
        while p < text.len() {
            let c = text[p..].chars().next().unwrap();
            if is_word_char(c) {
                p += c.len_utf8();
            } else {
                break;
            }
        }
        let name = text[name_start..p].to_string();
        if name.is_empty() || !text[p..].starts_with(" = Map.of(") {
            search = start + 1;
            continue;
        }
        let args_start = p + " = Map.of(".len();
        let semi = match text[args_start..].find(';') {
            Some(k) => args_start + k,
            None => break,
        };
        let chunk = &text[args_start..semi];
        if !chunk.ends_with(')') {
            search = start + 1;
            continue;
        }
        let args = &chunk[..chunk.len() - 1];
        consts.insert(name, pairs(args)?);
        search = semi + 1;
    }

    let mut entries: BTreeMap<i64, String> = BTreeMap::new();
    let mut defaults: BTreeMap<i64, i64> = BTreeMap::new();
    let reg_prefix = "register(";
    let mut search = 0usize;
    while let Some(rel) = text[search..].find(reg_prefix) {
        let start = search + rel;
        let mut p = start + reg_prefix.len();
        let digits_start = p;
        while p < text.len() && text[p..].chars().next().unwrap().is_ascii_digit() {
            p += 1;
        }
        let digits = &text[digits_start..p];
        let lid: i64 = match digits.parse() {
            Ok(v) if !digits.is_empty() => v,
            _ => {
                search = start + 1;
                continue;
            }
        };
        if !text[p..].starts_with(", create(\"") {
            search = start + 1;
            continue;
        }
        p += ", create(\"".len();
        let name_start = p;
        while p < text.len() {
            let c = text[p..].chars().next().unwrap();
            if c == '"' {
                break;
            }
            p += c.len_utf8();
        }
        if p >= text.len() {
            search = start + 1;
            continue;
        }
        let name = text[name_start..p].to_string();
        p += 1; // closing quote
        let mut arg: Option<String> = None;
        let matched;
        if text[p..].starts_with(')') {
            p += 1;
            matched = true;
        } else if text[p..].starts_with(", ") {
            let arg_start = p + 2;
            if text[arg_start..].starts_with("Map.of(") {
                let mut q = arg_start + "Map.of(".len();
                while q < text.len() {
                    let c = text[q..].chars().next().unwrap();
                    if c == ')' {
                        q += 1;
                        break;
                    }
                    q += c.len_utf8();
                }
                if q <= text.len() && text[..q].ends_with(')') {
                    let a = &text[arg_start..q];
                    if text[q..].starts_with(')') {
                        arg = Some(a.to_string());
                        p = q + 1;
                        matched = true;
                    } else {
                        matched = false;
                    }
                } else {
                    matched = false;
                }
            } else {
                let mut q = arg_start;
                while q < text.len() {
                    let c = text[q..].chars().next().unwrap();
                    if is_word_char(c) {
                        q += c.len_utf8();
                    } else {
                        break;
                    }
                }
                if q > arg_start && text[q..].starts_with(')') {
                    arg = Some(text[arg_start..q].to_string());
                    p = q + 1;
                    matched = true;
                } else {
                    matched = false;
                }
            }
        } else {
            matched = false;
        }
        if !matched {
            search = start + 1;
            continue;
        }
        let props = match &arg {
            None => BTreeMap::new(),
            Some(a) if a.starts_with("Map.of(") => pairs(a)?,
            Some(a) => match consts.get(a) {
                Some(p) => p.clone(),
                None => return Err(format!("unknown properties constant {a} at id {lid}")),
            },
        };
        let rendered = if name == FILTER_ME {
            state(&name, &props)
        } else {
            let mut props_mut = props;
            let new_name = upgrade(&name, &mut props_mut);
            state(&new_name, &props_mut)
        };
        entries.insert(lid, rendered);
        defaults.entry(lid >> 4).or_insert(lid);
        search = p;
    }

    let mut count = 0usize;
    for line in text.split('\n') {
        let trimmed = line.trim_start_matches(is_py_space);
        if let Some(rest) = trimmed.strip_prefix("register(") {
            let mut p = 0usize;
            while p < rest.len() && rest.as_bytes()[p].is_ascii_digit() {
                p += 1;
            }
            if p > 0 && rest[p..].starts_with(',') {
                count += 1;
            }
        }
    }
    if count != entries.len() {
        return Err(format!("parsed {} of {} register lines", entries.len(), count));
    }

    let mut out = vec![
        "-- Generated by tools/gen_legacy_blocks.py from vanilla 26.3's".to_string(),
        "-- BlockStateData (the 1.13 flattening table) and the block state fixers".to_string(),
        "-- DataFixers runs after it. Do not edit by hand.".to_string(),
        "--".to_string(),
        "-- states[id << 4 | meta]: the block state. %%FILTER_ME%% is vanilla's".to_string(),
        "-- marker for air unless a block entity says otherwise (the skulls).".to_string(),
        "-- defaults[id]: the first value registered for block id, which vanilla's".to_string(),
        "-- finalizeMaps uses for a meta the table has no entry for.".to_string(),
        "local states = {".to_string(),
    ];
    for (lid, st) in &entries {
        out.push(format!("  [{lid}] = \"{st}\","));
    }
    out.push("}".to_string());
    out.push("local defaults = {".to_string());
    for (bid, lid) in &defaults {
        out.push(format!("  [{bid}] = {lid},"));
    }
    out.push("}".to_string());
    out.push("return { states = states, defaults = defaults }".to_string());

    let out_path = root.join("mods/litematica/legacy_blocks.lua");
    fs::write(&out_path, out.join("\n") + "\n").map_err(|e| e.to_string())?;
    println!("{} states, {} blocks -> mods/litematica/legacy_blocks.lua", entries.len(), defaults.len());
    Ok(())
}