//! Take the comments out of the shaders a wasm module carries.
//!
//!     tools/rs_tool.sh wgsl_strip web-output/default/site/torch-client_bg.wasm [dir ...]

#[path = "wasm_common.rs"]
mod wasm_common;

use std::env;
use std::fs;
use std::path::Path;
use std::process;
use wasm_common::{comma_number, data_ranges};

const DOC: &str = "Take the comments out of the shaders a wasm module carries.\n\n    tools/rs_tool.sh wgsl_strip web-output/default/site/torch-client_bg.wasm [dir ...]";

fn fail(message: &str) -> ! {
    eprintln!("{}", message);
    process::exit(1);
}

fn comment_spans(source: &[u8]) -> Vec<(usize, usize)> {
    let mut spans = Vec::new();
    let mut at = 0usize;
    let end = source.len();
    while at < end {
        if at + 2 <= end && &source[at..at + 2] == b"//" {
            let mut stop = at;
            while stop < end && source[stop] != b'\n' {
                stop += 1;
            }
            spans.push((at, stop));
            at = stop;
        } else if at + 2 <= end && &source[at..at + 2] == b"/*" {
            let mut depth = 1usize;
            let mut stop = at + 2;
            while stop < end && depth > 0 {
                if stop + 2 <= end && &source[stop..stop + 2] == b"/*" {
                    depth += 1;
                    stop += 2;
                } else if stop + 2 <= end && &source[stop..stop + 2] == b"*/" {
                    depth -= 1;
                    stop += 2;
                } else {
                    stop += 1;
                }
            }
            spans.push((at, stop));
            at = stop;
        } else {
            at += 1;
        }
    }
    spans
}

fn walk_shaders(dir: &Path, out: &mut Vec<String>) {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(_) => return,
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let file_type = match entry.file_type() {
            Ok(file_type) => file_type,
            Err(_) => continue,
        };
        if file_type.is_dir() {
            walk_shaders(&path, out);
        } else {
            if let Some(name) = path.file_name().and_then(|name| name.to_str()) {
                if name.ends_with(".wgsl") {
                    out.push(path.to_string_lossy().into_owned());
                }
            }
        }
    }
}

fn shader_files(roots: &[String]) -> Vec<String> {
    let mut files = Vec::new();
    for root in roots {
        walk_shaders(Path::new(root), &mut files);
    }
    files.sort();
    files.dedup();
    files
}

fn default_roots() -> Vec<String> {
    let home = env::var("HOME").unwrap_or_else(|_| "~".to_string());
    let cargo_home = env::var("CARGO_HOME")
        .ok()
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| format!("{}/.cargo", home));
    let mut roots = vec!["src".to_string()];
    for candidate in [
        format!("{}/registry/src", cargo_home),
        format!("{}/git/checkouts", cargo_home),
    ] {
        if Path::new(&candidate).is_dir() {
            roots.push(candidate);
        }
    }
    roots
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() {
        return Some(0);
    }
    if needle.len() > haystack.len() {
        return None;
    }
    let first = needle[0];
    let limit = haystack.len() - needle.len();
    let mut index = 0usize;
    while index <= limit {
        if haystack[index] == first && &haystack[index..index + needle.len()] == needle {
            return Some(index);
        }
        index += 1;
    }
    None
}

fn strip(path: &str, roots: &[String]) {
    let mut module = fs::read(path).unwrap_or_else(|err| fail(&format!("{}: {}", path, err)));
    let segments = data_ranges(&module).unwrap_or_else(|err| fail(&err));

    let mut found = 0usize;
    let mut blanked = 0usize;
    for shader in shader_files(roots) {
        let source = fs::read(&shader).unwrap_or_else(|err| fail(&format!("{}: {}", shader, err)));
        if source.is_empty() {
            continue;
        }
        let spans = comment_spans(&source);
        if spans.is_empty() {
            continue;
        }
        let mut occurrences = Vec::new();
        for &(start, end) in &segments {
            let mut offset = 0usize;
            while offset < end - start {
                let relative = match find_subslice(&module[start + offset..end], &source) {
                    Some(relative) => relative,
                    None => break,
                };
                occurrences.push(start + offset + relative);
                offset += relative + source.len();
            }
        }
        if occurrences.is_empty() {
            continue;
        }
        found += 1;
        for at in occurrences {
            for &(begin, stop) in &spans {
                module[at + begin..at + stop].fill(b' ');
                blanked += stop - begin;
            }
        }
    }

    fs::write(path, &module).unwrap_or_else(|err| fail(&format!("{}: {}", path, err)));
    println!(
        "shaders: {} found, {} bytes of comment blanked",
        found,
        comma_number(blanked)
    );
}

fn main() {
    let argv: Vec<String> = env::args().collect();
    if argv.len() < 2 {
        fail(DOC);
    }
    let roots = if argv.len() > 2 {
        argv[2..].to_vec()
    } else {
        default_roots()
    };
    strip(&argv[1], &roots);
}