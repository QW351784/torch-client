//! Pack the bundled assets into the single archive the web build fetches.
//!
//!     tools/rs_tool.sh pack_assets
//!     tools/rs_tool.sh pack_assets --out somewhere.bin
//!     tools/rs_tool.sh pack_assets --root path/to/assets/minecraft
//!     tools/rs_tool.sh pack_assets --data path/to/data/minecraft
//!     tools/rs_tool.sh pack_assets --part singleplayer
//!
//! Layout:
//!     magic       8 bytes   b"MCASSET2"
//!     count       u32 LE    number of entries
//!     per entry:  u32 LE    path length, then that many UTF-8 bytes
//!                 u32 LE    blob length
//!     blobs       concatenated, in table order

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process;

const MAGIC: &[u8; 8] = b"MCASSET2";
const ASSET_KEY_PREFIX: &str = "assets/minecraft/";
const DATA_KEY_PREFIX: &str = "data/minecraft/";
const PACK_ICON_KEY: &str = "assets/minecraft/textures/gui/pack.png";
const DOC: &str = "Pack the bundled assets into the single archive the web build fetches.\n\n    tools/rs_tool.sh pack_assets [--root DIR] [--data DIR] [--out FILE] [--part NAME ...]";

fn fail(message: &str) -> ! {
    eprintln!("{}", message);
    process::exit(1);
}

fn usage_error(message: &str) -> ! {
    eprintln!("error: {}", message);
    process::exit(2);
}

fn repo_root() -> PathBuf {
    if let Ok(root) = env::var("TORCH_ROOT") {
        if !root.is_empty() {
            return PathBuf::from(root);
        }
    }
    env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
}

fn keep_rules(root: &Path, parts: &[String]) -> Vec<String> {
    let path = root.join("tools").join("asset_keep_list.txt");
    let text = fs::read_to_string(&path)
        .unwrap_or_else(|err| fail(&format!("{}: {}", path.display(), err)));
    let mut rules = Vec::new();
    let mut current = String::new();
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            current = line[1..line.len() - 1].to_string();
            continue;
        }
        if current.is_empty() || parts.iter().any(|part| part == &current) {
            rules.push(line.to_string());
        }
    }
    rules
}

fn kept(key: &str, rules: &[String]) -> bool {
    rules.iter().any(|rule| {
        if rule.ends_with('/') {
            key.starts_with(rule)
        } else {
            key == rule
        }
    })
}

fn collect(
    root: &Path,
    prefix: &str,
    parts: &[String],
    base: &Path,
    out: &mut Vec<(String, PathBuf)>,
) -> Result<(), String> {
    let rules = keep_rules(base, parts);
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let entries = fs::read_dir(&dir).map_err(|err| format!("{}: {}", dir.display(), err))?;
        for entry in entries {
            let entry = entry.map_err(|err| format!("{}: {}", dir.display(), err))?;
            let path = entry.path();
            let file_type = entry
                .file_type()
                .map_err(|err| format!("{}: {}", path.display(), err))?;
            if file_type.is_dir() {
                stack.push(path);
                continue;
            }
            if !file_type.is_file() && !path.is_file() {
                continue;
            }
            let relative = path
                .strip_prefix(root)
                .map_err(|err| format!("{}: {}", path.display(), err))?;
            let relative = relative.to_string_lossy().replace('\\', "/");
            let key = format!("{}{}", prefix, relative);
            if kept(&key, &rules) {
                out.push((key, path));
            }
        }
    }
    Ok(())
}

fn collect_pack_icon(root: &Path, out: &mut Vec<(String, PathBuf)>) {
    let icon = root.parent().and_then(|parent| parent.parent()).map(|parent| parent.join("pack.png"));
    if let Some(icon) = icon {
        if icon.is_file() {
            out.push((PACK_ICON_KEY.to_string(), icon));
        }
    }
}

fn pack(entries: &[(String, PathBuf)]) -> Vec<u8> {
    let mut table = Vec::new();
    let mut blobs = Vec::new();
    table.extend_from_slice(MAGIC);
    table.extend_from_slice(&(entries.len() as u32).to_le_bytes());
    for (key, path) in entries {
        let data = fs::read(path).unwrap_or_else(|err| fail(&format!("{}: {}", path.display(), err)));
        let encoded = key.as_bytes();
        let key_len = u32::try_from(encoded.len()).unwrap_or_else(|_| fail("asset path too long"));
        let blob_len = u32::try_from(data.len()).unwrap_or_else(|_| fail("asset blob too long"));
        table.extend_from_slice(&key_len.to_le_bytes());
        table.extend_from_slice(encoded);
        table.extend_from_slice(&blob_len.to_le_bytes());
        blobs.extend_from_slice(&data);
    }
    table.extend_from_slice(&blobs);
    table
}

fn main() {
    let base = repo_root();
    let mut root = base.join("reference/minecraft-26.3/assets/minecraft");
    let mut data = base.join("reference/minecraft-26.3/data/minecraft");
    let mut out = base.join("dist/assets.bin");
    let mut parts: Vec<String> = Vec::new();

    let argv: Vec<String> = env::args().collect();
    let mut index = 1usize;
    while index < argv.len() {
        let arg = &argv[index];
        if arg == "-h" || arg == "--help" {
            println!("{}", DOC);
            return;
        }
        let mut take_value = |name: &str| -> String {
            if let Some(value) = arg.strip_prefix(&format!("{}=", name)) {
                return value.to_string();
            }
            index += 1;
            if index >= argv.len() {
                usage_error(&format!("argument {}: expected one argument", name));
            }
            argv[index].clone()
        };
        if arg == "--root" || arg.starts_with("--root=") {
            root = PathBuf::from(take_value("--root"));
        } else if arg == "--data" || arg.starts_with("--data=") {
            data = PathBuf::from(take_value("--data"));
        } else if arg == "--out" || arg.starts_with("--out=") {
            out = PathBuf::from(take_value("--out"));
        } else if arg == "--part" || arg.starts_with("--part=") {
            parts.push(take_value("--part"));
        } else {
            usage_error(&format!("unrecognized arguments: {}", arg));
        }
        index += 1;
    }

    if !root.is_dir() {
        fail(&format!("no such assets root: {}", root.display()));
    }

    let mut entries: Vec<(String, PathBuf)> = Vec::new();
    if let Err(err) = collect(&root, ASSET_KEY_PREFIX, &[], &base, &mut entries) {
        fail(&err);
    }
    if data.is_dir() {
        if let Err(err) = collect(&data, DATA_KEY_PREFIX, &parts, &base, &mut entries) {
            fail(&err);
        }
        entries.sort();
    } else {
        eprintln!("no datapack at {}; packing assets only", data.display());
    }
    if !entries.iter().any(|(key, _)| key == PACK_ICON_KEY) {
        collect_pack_icon(&root, &mut entries);
        entries.sort();
    }
    if entries.is_empty() {
        fail(&format!("nothing to pack under {}", root.display()));
    }

    let packed = pack(&entries);
    if let Some(parent) = out.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)
                .unwrap_or_else(|err| fail(&format!("{}: {}", parent.display(), err)));
        }
    }
    fs::write(&out, &packed).unwrap_or_else(|err| fail(&format!("{}: {}", out.display(), err)));

    let raw: u64 = entries
        .iter()
        .map(|(_, path)| fs::metadata(path).map(|meta| meta.len()).unwrap_or(0))
        .sum();
    println!(
        "{} files, {:.1} MB -> {} ({:.1} MB)",
        entries.len(),
        raw as f64 / 1e6,
        out.display(),
        packed.len() as f64 / 1e6
    );
    println!("serve it with gzip or brotli; the JSON compresses about ten to one");
}