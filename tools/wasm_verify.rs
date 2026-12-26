//! Refuse to ship a module the page cannot start.
//!
//!     tools/rs_tool.sh wasm_verify web-output/hardened/site/torch-client_bg.wasm

#[path = "wasm_common.rs"]
mod wasm_common;

use std::env;
use std::fs;
use std::process;
use wasm_common::{
    element_name, exports, find_export, tables, EXTERNREF, GROWN_TABLE, REQUIRED_EXPORTS,
};

const DOC: &str = "Refuse to ship a module the page cannot start.\n\n    tools/rs_tool.sh wasm_verify web-output/hardened/site/torch-client_bg.wasm";

fn fail(message: &str) -> ! {
    eprintln!("{}", message);
    process::exit(1);
}

fn verify(path: &str) {
    let module = fs::read(path).unwrap_or_else(|err| fail(&format!("{}: {}", path, err)));
    let every = tables(&module).unwrap_or_else(|err| fail(&err));
    let exported = exports(&module).unwrap_or_else(|err| fail(&err));
    let mut problems: Vec<String> = Vec::new();

    for name in REQUIRED_EXPORTS {
        if find_export(&exported, name).is_none() {
            problems.push(format!("{} is not exported", name));
        }
    }

    if find_export(&exported, GROWN_TABLE).is_none() {
        problems.push(format!("{} is not exported; the glue cannot start", GROWN_TABLE));
    } else {
        let (_, what, index) = find_export(&exported, GROWN_TABLE).unwrap();
        if *what != 0x01 {
            problems.push(format!("{} is exported, but not as a table", GROWN_TABLE));
        } else if *index >= every.len() as u64 {
            problems.push(format!(
                "{} names table {}, and there are {}",
                GROWN_TABLE,
                index,
                every.len()
            ));
        } else {
            let (element, low, high) = every[*index as usize];
            let kind = element_name(element);
            if element != EXTERNREF {
                problems.push(format!(
                    "{} names table {}, which holds {}, not externref",
                    GROWN_TABLE, index, kind
                ));
            } else if let Some(high_value) = high {
                problems.push(format!(
                    "{} is table {}, {} {}..{}, and the glue grows it past {}",
                    GROWN_TABLE, index, kind, low, high_value, high_value
                ));
            }
        }
    }

    if !problems.is_empty() {
        eprintln!("{}: this module would not start:", path);
        for problem in &problems {
            eprintln!("  {}", problem);
        }
        for (index, (element, low, high)) in every.iter().enumerate() {
            let kind = element_name(*element);
            let high_text = match high {
                Some(value) => value.to_string(),
                None => "None".to_string(),
            };
            eprintln!(
                "  table {}: {} min={} max={}",
                index, kind, low, high_text
            );
        }
        process::exit(1);
    }

    let (_, _, index) = find_export(&exported, GROWN_TABLE).unwrap();
    let (element, low, _) = every[*index as usize];
    println!(
        "verify: {} is table {}, {} min={}, growable",
        GROWN_TABLE,
        index,
        element_name(element),
        low
    );
}

fn main() {
    let argv: Vec<String> = env::args().collect();
    if argv.len() != 2 {
        fail(DOC);
    }
    verify(&argv[1]);
}