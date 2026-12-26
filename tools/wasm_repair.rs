//! Repair what the optimiser breaks on this module.
//!
//!     tools/rs_tool.sh wasm_repair web-output/hardened/site/torch-client_bg.wasm

#[path = "wasm_common.rs"]
mod wasm_common;

use std::env;
use std::fs;
use std::process;
use wasm_common::{leb, name_at, sections, tables, uleb, EXTERNREF, GROWN_TABLE};

const DOC: &str = "Repair what the optimiser breaks on this module.\n\n    tools/rs_tool.sh wasm_repair web-output/hardened/site/torch-client_bg.wasm";
const TABLE_EXPORT: u8 = 0x01;

fn fail(message: &str) -> ! {
    eprintln!("{}", message);
    process::exit(1);
}

fn export_entries(module: &[u8], body: usize) -> Result<Vec<(String, u8, u64)>, String> {
    let mut at = body;
    let count = uleb(module, &mut at)?;
    let mut entries = Vec::new();
    for _ in 0..count {
        let label = name_at(module, &mut at)?;
        let what = *module
            .get(at)
            .ok_or_else(|| "unexpected end of export section".to_string())?;
        at += 1;
        let index = uleb(module, &mut at)?;
        entries.push((label, what, index));
    }
    Ok(entries)
}

fn repair(path: &str) {
    let module = fs::read(path).unwrap_or_else(|err| fail(&format!("{}: {}", path, err)));
    let every = tables(&module).unwrap_or_else(|err| fail(&err));
    let externrefs: Vec<usize> = every
        .iter()
        .enumerate()
        .filter(|(_, (element, _, _))| *element == EXTERNREF)
        .map(|(index, _)| index)
        .collect();
    if externrefs.len() != 1 {
        fail(&format!(
            "{}: expected exactly one externref table, found {}; not guessing which one the glue means",
            path,
            externrefs.len()
        ));
    }
    let correct = externrefs[0];

    let mut rebuilt = module[..module.len().min(8)].to_vec();
    let mut changed: Option<(u64, u64)> = None;
    let parsed = sections(&module).unwrap_or_else(|err| fail(&err));
    for section in parsed {
        if section.kind != 7 {
            rebuilt.extend_from_slice(&module[section.start..section.end]);
            continue;
        }
        let entries = export_entries(&module, section.body).unwrap_or_else(|err| fail(&err));
        let mut payload = Vec::new();
        payload.extend_from_slice(&leb(entries.len() as u64));
        for (label, what, mut index) in entries {
            if label == GROWN_TABLE && what == TABLE_EXPORT && index != correct as u64 {
                changed = Some((index, correct as u64));
                index = correct as u64;
            }
            let encoded = label.as_bytes();
            payload.extend_from_slice(&leb(encoded.len() as u64));
            payload.extend_from_slice(encoded);
            payload.push(what);
            payload.extend_from_slice(&leb(index));
        }
        rebuilt.push(section.kind);
        rebuilt.extend_from_slice(&leb(payload.len() as u64));
        rebuilt.extend_from_slice(&payload);
    }

    match changed {
        None => println!(
            "repair: nothing to repair, {} already names table {}",
            GROWN_TABLE, correct
        ),
        Some((was, now)) => {
            fs::write(path, &rebuilt)
                .unwrap_or_else(|err| fail(&format!("{}: {}", path, err)));
            println!(
                "repair: {} pointed at table {}, now table {} (the externref one)",
                GROWN_TABLE, was, now
            );
        }
    }
}

fn main() {
    let argv: Vec<String> = env::args().collect();
    if argv.len() != 2 {
        fail(DOC);
    }
    repair(&argv[1]);
}