//! Rust port of `tools/gen_push_reactions.py`.
//! Generates `push_reactions.rs` on stdout from vanilla `Blocks.java` and
//! `BlockEntityTypes.java`.

use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

const COLORS: &[&str] = &[
    "white", "orange", "magenta", "light_blue", "yellow", "lime", "pink", "gray",
    "light_gray", "cyan", "purple", "blue", "brown", "green", "red", "black",
];

const WEATHER_PREFIXES: &[&str] = &[
    "", "exposed_", "weathered_", "oxidized_", "waxed_", "waxed_exposed_",
    "waxed_weathered_", "waxed_oxidized_",
];

fn root() -> PathBuf {
    env::var_os("TORCH_ROOT")
        .map(PathBuf::from)
        .unwrap_or_else(|| env::current_dir().unwrap_or_else(|_| PathBuf::from(".")))
}

fn is_py_space(c: char) -> bool {
    c.is_whitespace() || ('\u{1c}'..='\u{1f}').contains(&c)
}

fn strip_py(s: &str) -> &str {
    s.trim_matches(is_py_space)
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

fn parse_word_at(s: &str, p: usize) -> Option<(String, usize)> {
    let mut q = p;
    while q < s.len() {
        let c = s[q..].chars().next().unwrap();
        if is_word(c) {
            q += c.len_utf8();
        } else {
            break;
        }
    }
    if q == p {
        None
    } else {
        Some((s[p..q].to_string(), q))
    }
}

fn rust_reaction(java: &str) -> Result<&'static str, String> {
    match java {
        "PUSH_PULL" | "NORMAL" => Ok("Normal"),
        "POPPED" | "DESTROY" => Ok("Destroy"),
        "IMMOVEABLE" | "BLOCK" => Ok("Block"),
        "PUSH" | "PUSH_ONLY" => Ok("PushOnly"),
        _ => Err(format!("gen_push_reactions: no client variant for PushReaction.{java}")),
    }
}

fn statements(body: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut depth = 0i32;
    let mut start = 0usize;
    for (i, c) in body.char_indices() {
        if c == '(' || c == '{' {
            depth += 1;
        } else if c == ')' || c == '}' {
            depth -= 1;
        } else if c == ';' && depth == 0 {
            out.push(strip_py(&body[start..i]).to_string());
            start = i + 1;
        }
    }
    out
}

fn find_push_reactions(text: &str) -> Vec<String> {
    let needle = "pushReaction(PushReaction.";
    let mut out = Vec::new();
    let mut search = 0usize;
    while let Some(rel) = text[search..].find(needle) {
        let p = search + rel + needle.len();
        let start = p;
        let mut q = p;
        while q < text.len() {
            let c = text[q..].chars().next().unwrap();
            if is_word(c) {
                q += c.len_utf8();
            } else {
                break;
            }
        }
        if q > start && text[q..].starts_with(')') {
            out.push(text[start..q].to_string());
            search = q + 1;
        } else {
            search = start;
        }
    }
    out
}

fn static_methods(src: &str) -> Vec<(String, usize, usize)> {
    // regex: (?:private|public) static [\w.<>?]+ (\w+)\([^)]*\) \{
    let mut out = Vec::new();
    let len = src.len();
    let mut i = 0usize;
    while i < len {
        let rest = &src[i..];
        let prefix_len = if rest.starts_with("private static ") {
            "private static ".len()
        } else if rest.starts_with("public static ") {
            "public static ".len()
        } else {
            let c = rest.chars().next().unwrap();
            i += c.len_utf8();
            continue;
        };
        let mut p = i + prefix_len;
        // type: [\w.<>?]+
        let type_start = p;
        while p < len {
            let c = src[p..].chars().next().unwrap();
            if is_word(c) || matches!(c, '.' | '<' | '>' | '?') {
                p += c.len_utf8();
            } else {
                break;
            }
        }
        if p == type_start {
            i += 1;
            continue;
        }
        if !src[p..].starts_with(' ') {
            i += 1;
            continue;
        }
        p += 1;
        let name = match parse_word_at(src, p) {
            Some((w, q)) => {
                p = q;
                w
            }
            None => {
                i += 1;
                continue;
            }
        };
        if !src[p..].starts_with('(') {
            i += 1;
            continue;
        }
        let close = match src[p..].find(')') {
            Some(k) => p + k,
            None => break,
        };
        p = close + 1;
        if !src[p..].starts_with(" {") {
            i += 1;
            continue;
        }
        p += 2;
        let body_start = p;
        let mut depth = 1i32;
        let mut q = p;
        while q < len && depth > 0 {
            let c = src[q..].chars().next().unwrap();
            if c == '{' {
                depth += 1;
            } else if c == '}' {
                depth -= 1;
            }
            q += c.len_utf8();
        }
        out.push((name, body_start, q));
        i = p; // re.finditer continues just after the opening brace
    }
    out
}

fn helpers(src: &str) -> Result<Vec<(String, String)>, String> {
    let mut found: Vec<(String, String)> = Vec::new();
    for (name, start, end) in static_methods(src) {
        let reactions = find_push_reactions(&src[start..end]);
        if let Some(last) = reactions.last() {
            let r = rust_reaction(last)?.to_string();
            if let Some(entry) = found.iter_mut().find(|(n, _)| n == &name) {
                entry.1 = r;
            } else {
                found.push((name, r));
            }
        }
    }
    Ok(found)
}

fn upper_consts(text: &str) -> Vec<(String, usize, usize)> {
    // \b([A-Z][A-Z0-9_]*)
    let mut out = Vec::new();
    let mut i = 0usize;
    while i < text.len() {
        let c = text[i..].chars().next().unwrap();
        let boundary = i == 0 || !is_word(text[..i].chars().next_back().unwrap());
        if boundary && c.is_ascii_uppercase() {
            let start = i;
            let mut p = i + 1;
            while p < text.len() {
                let ch = text[p..].chars().next().unwrap();
                if ch.is_ascii_uppercase() || ch.is_ascii_digit() || ch == '_' {
                    p += 1;
                } else {
                    break;
                }
            }
            out.push((text[start..p].to_string(), start, p));
            i = p;
        } else {
            i += c.len_utf8();
        }
    }
    out
}

fn parse_ids_tail(tail: &str) -> Option<String> {
    // " = (?:BlockItemId\.)?create\(\"([a-z0-9_]+)\""
    let mut p = 0usize;
    if !tail[p..].starts_with(" = ") {
        return None;
    }
    p += 3;
    if tail[p..].starts_with("BlockItemId.") {
        p += "BlockItemId.".len();
    }
    if !tail[p..].starts_with("create(\"") {
        return None;
    }
    p += "create(\"".len();
    let start = p;
    while p < tail.len() {
        let c = tail[p..].chars().next().unwrap();
        if c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' {
            p += 1;
        } else {
            break;
        }
    }
    if p == start || !tail[p..].starts_with('"') {
        return None;
    }
    Some(tail[start..p].to_string())
}

fn parse_simple_tail(tail: &str, method: &str) -> Option<String> {
    // " = METHOD\(\"(\w+)\"\)"
    let prefix = format!(" = {method}(\"");
    if !tail.starts_with(&prefix) {
        return None;
    }
    let start = prefix.len();
    let (word, end) = parse_word_at(tail, start)?;
    if !tail[end..].starts_with("\")") {
        return None;
    }
    Some(word)
}

fn parse_special(tail: &str) -> Option<[String; 4]> {
    let mut p = 0usize;
    let mut groups: Vec<String> = Vec::new();
    for idx in 0..4 {
        if !tail[p..].starts_with('"') {
            return None;
        }
        p += 1;
        let (word, end) = parse_word_at(tail, p)?;
        p = end;
        if !tail[p..].starts_with('"') {
            return None;
        }
        p += 1;
        groups.push(word);
        if idx < 3 {
            if !tail[p..].starts_with(", ") {
                return None;
            }
            p += 2;
        } else if !tail[p..].starts_with(')') {
            return None;
        }
    }
    Some([groups.remove(0), groups.remove(0), groups.remove(0), groups.remove(0)])
}

struct IdTables {
    ids: BTreeMap<String, Vec<String>>,
    colors: BTreeMap<String, Vec<String>>,
    copper: BTreeMap<String, Vec<String>>,
}

fn id_tables(root: &Path, mc_dir: &Path) -> Result<IdTables, String> {
    let mut tables = IdTables { ids: BTreeMap::new(), colors: BTreeMap::new(), copper: BTreeMap::new() };
    let special_needle = "COPPER_BLOCK_SPECIAL_NAMES = new WeatheringCopperCollection.ByState(";
    for holder in ["BlockIds", "BlockItemIds"] {
        let path = root.join(mc_dir).join("references").join(format!("{holder}.java"));
        let text = fs::read_to_string(path).map_err(|e| e.to_string())?;
        for (const_name, _start, end) in upper_consts(&text) {
            let tail = &text[end..];
            let key = format!("{holder}.{const_name}");
            if let Some(name) = parse_ids_tail(tail) {
                tables.ids.insert(key.clone(), vec![name]);
            }
            if let Some(base) = parse_simple_tail(tail, "createSimpleColored") {
                tables.colors.insert(key.clone(), COLORS.iter().map(|c| format!("{c}_{base}")).collect());
            }
            if let Some(base) = parse_simple_tail(tail, "createSimpleCopper") {
                tables.copper.insert(key.clone(), WEATHER_PREFIXES.iter().map(|p| format!("{p}{base}")).collect());
            }
        }
        if let Some(rel) = text.find(special_needle) {
            let tail = &text[rel + special_needle.len()..];
            if let Some(groups) = parse_special(tail) {
                let mut names = Vec::new();
                for (idx, prefix) in WEATHER_PREFIXES.iter().enumerate() {
                    names.push(format!("{prefix}{}", groups[idx % 4]));
                }
                tables.copper.insert(format!("{holder}.COPPER_BLOCK"), names);
            }
        }
    }
    Ok(tables)
}

fn parse_collection_stmt(st: &str) -> Option<(String, String, String)> {
    let (const_name, mut p) = parse_word_at(st, 0)?;
    if !st[p..].starts_with(" = ") {
        return None;
    }
    p += 3;
    let call_start = p;
    while p < st.len() {
        let c = st[p..].chars().next().unwrap();
        if is_word(c) || c == '.' {
            p += c.len_utf8();
        } else {
            break;
        }
    }
    if p == call_start {
        return None;
    }
    let call = st[call_start..p].to_string();
    if !st[p..].starts_with('(') {
        return None;
    }
    p += 1;
    let rest = &st[p..];
    let prefix = if rest.starts_with("BlockIds.") {
        "BlockIds."
    } else if rest.starts_with("BlockItemIds.") {
        "BlockItemIds."
    } else {
        return None;
    };
    p += prefix.len();
    let (word, _end) = parse_word_at(st, p)?;
    Some((const_name, call, format!("{prefix}{word}")))
}

fn find_copy_source(st: &str) -> Option<String> {
    // of(?:Full|Legacy)Copy\((?:\(BlockBehaviour\))?(\w+)(?:\.weathering\(\)\.pick\(\w+\))?\)
    let len = st.len();
    let mut i = 0usize;
    while i < len {
        let rest = &st[i..];
        let prefix_len = if rest.starts_with("ofFullCopy(") {
            "ofFullCopy(".len()
        } else if rest.starts_with("ofLegacyCopy(") {
            "ofLegacyCopy(".len()
        } else {
            let c = rest.chars().next().unwrap();
            i += c.len_utf8();
            continue;
        };
        let mut p = i + prefix_len;
        if st[p..].starts_with("(BlockBehaviour)") {
            p += "(BlockBehaviour)".len();
        }
        if let Some((word, q)) = parse_word_at(st, p) {
            p = q;
            if st[p..].starts_with(".weathering().pick(") {
                let mut r = p + ".weathering().pick(".len();
                if let Some((_, q2)) = parse_word_at(st, r) {
                    r = q2;
                    if st[r..].starts_with(')') {
                        p = r + 1;
                    } else {
                        p = r;
                    }
                }
            }
            if st[p..].starts_with(')') {
                return Some(word);
            }
        }
        let c = st[i..].chars().next().unwrap();
        i += c.len_utf8();
    }
    None
}

fn parse_stair_source(st: &str) -> Option<String> {
    // \w+ = register(?:Legacy)?(?:Stair|Slab|Wall)\([\w.]+, (\w+)\)
    fn try_after(st: &str, p: usize) -> Option<String> {
        let rest = &st[p..];
        let typ = ["Stair", "Slab", "Wall"].iter().find(|t| rest.starts_with(**t))?;
        let mut q = p + typ.len();
        if !st[q..].starts_with('(') {
            return None;
        }
        q += 1;
        let start = q;
        while q < st.len() {
            let c = st[q..].chars().next().unwrap();
            if is_word(c) || c == '.' {
                q += c.len_utf8();
            } else {
                break;
            }
        }
        if q == start || !st[q..].starts_with(", ") {
            return None;
        }
        q += 2;
        let (word, q2) = parse_word_at(st, q)?;
        if !st[q2..].starts_with(')') {
            return None;
        }
        Some(word)
    }

    let (_const, p) = parse_word_at(st, 0)?;
    let rest = &st[p..];
    if !rest.starts_with(" = register") {
        return None;
    }
    let p = p + " = register".len();
    if let Some(name) = try_after(st, p) {
        return Some(name);
    }
    if st[p..].starts_with("Legacy") {
        return try_after(st, p + "Legacy".len());
    }
    None
}

fn contains_helper_call(st: &str, name: &str) -> bool {
    let needle = format!("{name}(");
    let mut search = 0usize;
    while let Some(rel) = st[search..].find(&needle) {
        let idx = search + rel;
        let prev_ok = idx == 0 || !is_word(st[..idx].chars().next_back().unwrap());
        if prev_ok {
            return true;
        }
        let c = st[idx..].chars().next().unwrap();
        search = idx + c.len_utf8();
    }
    false
}

fn find_blocks_refs(text: &str) -> Vec<String> {
    let needle = "Blocks.";
    let mut out = Vec::new();
    let mut search = 0usize;
    while let Some(rel) = text[search..].find(needle) {
        let p = search + rel + needle.len();
        if let Some((word, end)) = parse_word_at(text, p) {
            out.push(word);
            search = end;
        } else {
            search = p;
        }
    }
    out
}

fn usage() -> &'static str {
    "usage: gen_push_reactions.py [-h] [--version VERSION]\n\nGenerate push_reactions.rs on stdout.\n\noptions:\n  -h, --help            show this help message and exit\n  --version VERSION     reference/minecraft-<version> tree to read (default 26.3)\n"
}

fn run() -> Result<(), String> {
    let mut version = "26.3".to_string();
    let mut args = env::args().skip(1);
    while let Some(arg) = args.next() {
        if arg == "-h" || arg == "--help" {
            print!("{}", usage());
            std::process::exit(0);
        } else if arg == "--version" {
            version = match args.next() {
                Some(v) => v,
                None => {
                    eprint!("{}", usage());
                    std::process::exit(2);
                }
            };
        } else if let Some(v) = arg.strip_prefix("--version=") {
            version = v.to_string();
        } else {
            eprint!("{}", usage());
            eprintln!("gen_push_reactions.py: error: unrecognized arguments: {arg}");
            std::process::exit(2);
        }
    }

    let root = root();
    let mc_dir = PathBuf::from("reference").join(format!("minecraft-{version}")).join("net/minecraft");
    let block = root.join(&mc_dir).join("world/level/block");
    let src = fs::read_to_string(block.join("Blocks.java")).map_err(|e| e.to_string())?;
    let helper = helpers(&src)?;
    let static_start = src.find("   static {").ok_or_else(|| "substring not found".to_string())?;
    let static_src = &src[static_start..];
    let brace = static_src.find('{').ok_or_else(|| "substring not found".to_string())?;
    let static_body = &static_src[brace + 1..];
    let tables = id_tables(&root, &mc_dir)?;

    let mut names_of: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut reaction: BTreeMap<String, String> = BTreeMap::new();
    for st in statements(static_body) {
        let (const_name, call, ref_name) = match parse_collection_stmt(&st) {
            Some(v) => v,
            None => continue,
        };
        let names = if call == "ColorCollection.registerBlocks" {
            tables.colors.get(&ref_name).cloned().unwrap_or_default()
        } else if call == "WeatheringCopperCollection.registerBlocks" {
            tables.copper.get(&ref_name).cloned().unwrap_or_default()
        } else {
            tables.ids.get(&ref_name).cloned().unwrap_or_default()
        };
        names_of.insert(const_name.clone(), names);
        let direct = find_push_reactions(&st);
        let copy = find_copy_source(&st);
        let stair = parse_stair_source(&st);
        let used = helper.iter().find(|(h, _)| contains_helper_call(&st, h)).map(|(h, _)| h.clone());
        let r = if let Some(last) = direct.last() {
            rust_reaction(last)?.to_string()
        } else if let Some(h) = used {
            helper.iter().find(|(n, _)| *n == h).map(|(_, r)| r.clone()).unwrap_or_else(|| "Normal".to_string())
        } else if let Some(src_name) = copy {
            reaction.get(&src_name).cloned().unwrap_or_else(|| "Normal".to_string())
        } else if let Some(src_name) = stair {
            reaction.get(&src_name).cloned().unwrap_or_else(|| "Normal".to_string())
        } else {
            "Normal".to_string()
        };
        reaction.insert(const_name, r);
    }

    let bet = fs::read_to_string(block.join("entity/BlockEntityTypes.java")).map_err(|e| e.to_string())?;
    let mut entity: BTreeSet<String> = BTreeSet::new();
    for c in find_blocks_refs(&bet) {
        if let Some(names) = names_of.get(&c) {
            for n in names {
                entity.insert(n.clone());
            }
        }
    }

    let mut by: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (const_name, r) in &reaction {
        if r != "Normal" {
            if let Some(names) = names_of.get(const_name) {
                by.entry(r.clone()).or_default().extend(names.iter().cloned());
            }
        }
    }

    let mut out = String::new();
    out.push_str("//! Generated by `tools/gen_push_reactions.py` from Blocks.java and BlockEntityTypes.java.\n\n");
    out.push_str("use super::PushReaction;\n\n");
    out.push_str("/// `BlockBehaviour.getPistonPushReaction`, by block id.\n");
    out.push_str("pub(super) fn push_reaction(id: &str) -> PushReaction {\n    match id {\n");
    for (r, names) in &by {
        let mut sorted = names.clone();
        sorted.sort();
        let joined: Vec<String> = sorted.iter().map(|n| format!("\"{n}\"")).collect();
        out.push_str("        ");
        out.push_str(&joined.join("\n        | "));
        out.push_str(&format!(" => PushReaction::{r},\n"));
    }
    out.push_str("        _ => PushReaction::Normal,\n    }\n}\n\n");
    out.push_str("/// `BlockStateBase.hasBlockEntity`, by block id.\n");
    out.push_str("pub(super) fn has_block_entity(id: &str) -> bool {\n    matches!(\n        id,\n        ");
    let joined: Vec<String> = entity.iter().map(|n| format!("\"{n}\"")).collect();
    out.push_str(&joined.join("\n            | "));
    out.push_str("\n    )\n}\n");
    let _ = std::io::stdout().write_all(out.as_bytes());
    Ok(())
}

fn main() {
    if let Err(e) = run() {
        eprintln!("{e}");
        std::process::exit(1);
    }
}