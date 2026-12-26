//! Keep a stripped wasm module debuggable.
//!
//!     tools/rs_tool.sh wasm_symbols dump   dist/torch-client_bg.wasm dist-symbols.txt
//!     tools/rs_tool.sh wasm_symbols strip  dist/torch-client_bg.wasm
//!     tools/rs_tool.sh wasm_symbols resolve dist-symbols.txt 112876 98304

#[path = "wasm_common.rs"]
mod wasm_common;

use std::collections::HashMap;
use std::env;
use std::fs;
use std::process;
use wasm_common::{comma_number, function_names, name_section, sections, uleb};

const DOC: &str = "Keep a stripped wasm module debuggable.\n\n    tools/rs_tool.sh wasm_symbols dump   dist/torch-client_bg.wasm dist-symbols.txt\n    tools/rs_tool.sh wasm_symbols strip  dist/torch-client_bg.wasm\n    tools/rs_tool.sh wasm_symbols resolve dist-symbols.txt 112876 98304";

fn fail(message: &str) -> ! {
    eprintln!("{}", message);
    process::exit(1);
}

fn read_bytes(path: &str) -> Vec<u8> {
    fs::read(path).unwrap_or_else(|err| fail(&format!("{}: {}", path, err)))
}

fn dump(module_path: &str, out_path: &str) {
    let data = read_bytes(module_path);
    let payload = match name_section(&data) {
        Ok(Some(payload)) => payload,
        Ok(None) => fail(&format!("{} has no name section; nothing to dump", module_path)),
        Err(err) => fail(&err),
    };
    let names = function_names(payload).unwrap_or_else(|err| fail(&err));
    let mut out = String::new();
    for (index, name) in &names {
        out.push_str(&format!("{}\t{}\n", index, name));
    }
    fs::write(out_path, out).unwrap_or_else(|err| fail(&format!("{}: {}", out_path, err)));
    println!("{}: {} names", out_path, names.len());
}

fn strip(module_path: &str) {
    let data = read_bytes(module_path);
    let parsed = sections(&data).unwrap_or_else(|err| fail(&err));
    let mut kept = data[..data.len().min(8)].to_vec();
    let mut removed = 0usize;
    for section in parsed {
        if section.kind == 0 {
            let mut at = section.body;
            let length = uleb(&data, &mut at).unwrap_or_else(|err| fail(&err)) as usize;
            let end = at
                .checked_add(length)
                .unwrap_or_else(|| fail("custom section name length overflow"));
            if end <= data.len() && &data[at..end] == b"name" {
                removed = section.size;
                continue;
            }
        }
        kept.extend_from_slice(&data[section.start..section.end]);
    }
    if removed == 0 {
        println!("{}: no name section, left alone", module_path);
        return;
    }
    fs::write(module_path, &kept).unwrap_or_else(|err| fail(&format!("{}: {}", module_path, err)));
    println!(
        "{}: {} -> {} bytes ({} of names)",
        module_path,
        comma_number(data.len()),
        comma_number(kept.len()),
        comma_number(removed)
    );
}

fn resolve(table_path: &str, indices: &[String]) {
    let table = fs::read_to_string(table_path)
        .unwrap_or_else(|err| fail(&format!("{}: {}", table_path, err)));
    let mut names: HashMap<String, String> = HashMap::new();
    for raw in table.split_inclusive('\n') {
        let line = raw.strip_suffix('\n').unwrap_or(raw);
        let (index, name) = match line.find('\t') {
            Some(pos) => (&line[..pos], &line[pos + 1..]),
            None => (line, ""),
        };
        names.insert(index.to_string(), name.to_string());
    }
    for index in indices {
        let name = names
            .get(index)
            .map(|value| value.as_str())
            .unwrap_or("<not in the table>");
        println!("{}\t{}", index, name);
    }
}

fn main() {
    let argv: Vec<String> = env::args().collect();
    if argv.len() < 3 {
        fail(DOC);
    }
    match (argv[1].as_str(), argv.len()) {
        ("dump", 4) => dump(&argv[2], &argv[3]),
        ("strip", 3) => strip(&argv[2]),
        ("resolve", len) if len >= 4 => resolve(&argv[2], &argv[3..]),
        _ => fail(DOC),
    }
}