//! Drop the toolchain fingerprint from a wasm module.
//!
//!     tools/rs_tool.sh wasm_scrub web-output/hardened/site/torch-client_bg.wasm

#[path = "wasm_common.rs"]
mod wasm_common;

use std::env;
use std::fs;
use std::process;
use wasm_common::{comma_number, sections, uleb};

const DOC: &str = "Drop the toolchain fingerprint from a wasm module.\n\n    tools/rs_tool.sh wasm_scrub web-output/hardened/site/torch-client_bg.wasm";

fn fail(message: &str) -> ! {
    eprintln!("{}", message);
    process::exit(1);
}

fn scrub(path: &str) {
    let module = fs::read(path).unwrap_or_else(|err| fail(&format!("{}: {}", path, err)));
    let parsed = sections(&module).unwrap_or_else(|err| fail(&err));
    let mut kept = module[..module.len().min(8)].to_vec();
    let mut dropped = 0usize;
    for section in parsed {
        if section.kind == 0 {
            let mut at = section.body;
            let length = uleb(&module, &mut at).unwrap_or_else(|err| fail(&err)) as usize;
            let end = at
                .checked_add(length)
                .unwrap_or_else(|| fail("custom section name length overflow"));
            if end <= module.len() && &module[at..end] == b"producers" {
                dropped = section.size;
                continue;
            }
        }
        kept.extend_from_slice(&module[section.start..section.end]);
    }
    if dropped == 0 {
        println!("scrub: no producers section, nothing to drop");
        return;
    }
    fs::write(path, &kept).unwrap_or_else(|err| fail(&format!("{}: {}", path, err)));
    println!(
        "scrub: producers dropped, {} -> {} bytes",
        comma_number(module.len()),
        comma_number(kept.len())
    );
}

fn main() {
    let argv: Vec<String> = env::args().collect();
    if argv.len() != 2 {
        fail(DOC);
    }
    scrub(&argv[1]);
}