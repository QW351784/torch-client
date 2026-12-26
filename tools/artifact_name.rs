//! Rust implementation of the old `artifact_name.py` build helper.
//! Reads the `[features]` table from Cargo.toml, resolves the enabled feature set
//! for the given cargo-style arguments, and prints the release artifact name.

use std::collections::HashSet;
use std::env;
use std::fs;
use std::path::PathBuf;
use std::process::ExitCode;

fn root() -> PathBuf {
    env::var_os("TORCH_ROOT")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
}

fn strip_comment(line: &str) -> &str {
    let mut in_string = false;
    let mut escaped = false;
    for (i, ch) in line.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        if ch == '\\' && in_string {
            escaped = true;
        } else if ch == '"' {
            in_string = !in_string;
        } else if ch == '#' && !in_string {
            return &line[..i];
        }
    }
    line
}

fn section_name(line: &str) -> Option<String> {
    let t = line.trim();
    if t.starts_with('[') && t.ends_with(']') {
        Some(t.trim_matches(|c| c == '[' || c == ']').trim().to_string())
    } else {
        None
    }
}

fn quoted_strings(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut chars = text.chars();
    while let Some(ch) = chars.next() {
        if ch != '"' {
            continue;
        }
        let mut s = String::new();
        let mut escaped = false;
        for c in chars.by_ref() {
            if escaped {
                s.push(c);
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == '"' {
                break;
            } else {
                s.push(c);
            }
        }
        out.push(s);
    }
    out
}

fn feature_table() -> Result<Vec<(String, Vec<String>)>, String> {
    let path = root().join("Cargo.toml");
    let text = fs::read_to_string(&path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    let mut table: Vec<(String, Vec<String>)> = Vec::new();
    let mut in_features = false;
    let mut current: Option<(String, String, i32)> = None;
    for raw in text.lines() {
        let line = strip_comment(raw).trim();
        if current.is_none() && section_name(line).is_some() {
            in_features = section_name(line).as_deref() == Some("features");
            continue;
        }
        if !in_features {
            continue;
        }
        if current.is_none() {
            let Some((key, rest)) = line.split_once('=') else {
                continue;
            };
            let key = key.trim();
            if key.is_empty() || key.starts_with('.') {
                continue;
            }
            let depth = bracket_delta(rest);
            current = Some((key.to_string(), rest.to_string(), depth));
        } else if let Some((_, value, depth)) = current.as_mut() {
            value.push(' ');
            value.push_str(line);
            *depth += bracket_delta(line);
        }
        if let Some((_, value, depth)) = current.as_ref() {
            if *depth <= 0 && (value.contains('[') || value.contains('"')) {
                let (key, value, _) = current.take().unwrap();
                table.push((key, quoted_strings(&value)));
            }
        }
    }
    Ok(table)
}

fn bracket_delta(s: &str) -> i32 {
    let mut delta = 0;
    let mut in_string = false;
    let mut escaped = false;
    for ch in s.chars() {
        if escaped {
            escaped = false;
            continue;
        }
        if ch == '\\' && in_string {
            escaped = true;
        } else if ch == '"' {
            in_string = !in_string;
        } else if !in_string {
            if ch == '[' {
                delta += 1;
            } else if ch == ']' {
                delta -= 1;
            }
        }
    }
    delta
}

fn requested(args: &[String]) -> (bool, bool, Vec<String>) {
    let (mut defaults, mut every) = (true, false);
    let mut asked = Vec::new();
    let mut i = 0;
    while i < args.len() {
        let a = &args[i];
        if a == "--no-default-features" {
            defaults = false;
        } else if a == "--all-features" {
            every = true;
        } else if (a == "--features" || a == "-F") && i + 1 < args.len() {
            asked.push(args[i + 1].clone());
            i += 1;
        } else if let Some(v) = a.strip_prefix("--features=").or_else(|| a.strip_prefix("-F=")) {
            asked.push(v.to_string());
        }
        i += 1;
    }
    let names = asked
        .iter()
        .flat_map(|s| s.replace(',', " ").split_whitespace().map(|n| n.rsplit('/').next().unwrap_or(n).to_string()).collect::<Vec<_>>())
        .collect();
    (defaults, every, names)
}

fn enabled(table: &[(String, Vec<String>)], args: &[String]) -> HashSet<String> {
    let (defaults, every, names) = requested(args);
    if every {
        return table.iter().map(|(k, _)| k.clone()).collect();
    }
    let mut todo = names;
    if defaults {
        todo.push("default".to_string());
    }
    let mut on = HashSet::new();
    while let Some(f) = todo.pop() {
        if on.contains(&f) {
            continue;
        }
        let Some((_, deps)) = table.iter().find(|(k, _)| *k == f) else {
            continue;
        };
        on.insert(f);
        todo.extend(deps.iter().cloned());
    }
    on
}

fn artifact_name(platform: &str, on: &HashSet<String>) -> Result<String, String> {
    let gui = if on.contains("click_gui") { "-clickgui" } else { "" };
    let s = match platform {
        "linux" => format!("torch-client{gui}-linux-x86_64.zip"),
        "linux-aarch64" => format!("torch-client{gui}-linux-aarch64.zip"),
        "macos-x86_64" => format!("torch-client{gui}-macos-x86_64.zip"),
        "macos-aarch64" => format!("torch-client{gui}-macos-aarch64.zip"),
        "windows" => format!("torch-client{gui}-windows-x86_64.exe.zip"),
        "android" => format!(
            "torch-client-android-arm64{}.apk",
            if on.contains("opengl") { "-opengl" } else { "" }
        ),
        "web" => {
            let mobile = if on.contains("mobile_ui") { "-mobile" } else { "" };
            let legit = if on.contains("click_gui") { "" } else { "-legit" };
            format!("torch-client-html{mobile}{legit}-beta.html")
        }
        _ => return Err(format!("unknown platform {platform:?} (linux, linux-aarch64, macos-x86_64, macos-aarch64, windows, android, web)")),
    };
    Ok(s)
}

fn run() -> Result<(), String> {
    let args: Vec<String> = env::args().skip(1).collect();
    if args.len() < 2 || !matches!(args[0].as_str(), "name" | "has") {
        return Err("usage: artifact_name.py name PLATFORM [cargo args...]\n       artifact_name.py has FEATURE [cargo args...]".into());
    }
    let mode = args[0].as_str();
    let subject = args[1].as_str();
    let table = feature_table()?;
    let on = enabled(&table, &args[2..]);
    if mode == "has" {
        return if on.contains(subject) { Ok(()) } else { Err(String::new()) };
    }
    let result = artifact_name(subject, &on)?;
    if matches!(subject, "linux" | "windows") {
        let updater = root().join("src/client/self_update.rs");
        if updater.exists() {
            let text = fs::read_to_string(&updater).map_err(|e| e.to_string())?;
            if !text.contains(&format!("\"{result}\"")) {
                return Err(format!(
                    "{result} is not one of the names self_update asks for; change both together"
                ));
            }
        }
    }
    println!("{result}");
    Ok(())
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(msg) => {
            if !msg.is_empty() {
                eprintln!("{msg}");
            }
            ExitCode::from(1)
        }
    }
}
