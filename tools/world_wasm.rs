#![allow(dead_code)]
//! Rewrite the threaded world wasm so wait/wake ops become wrapper calls.
//!
//!     tools/rs_tool.sh world_wasm in.wasm out.wasm
//!
//! Ported from `tools/world_wasm.py`; `pack_single_html.rs` also calls
//! `patch` directly.

#[path = "wasm_common.rs"]
mod wasm_common;

use std::collections::HashMap;
use std::env;
use std::fs;
use std::process;
use wasm_common::uleb;

const DOC: &str = "Rewrite the threaded world wasm so wait/wake ops become wrapper calls.\n\n    tools/rs_tool.sh world_wasm in.wasm out.wasm";

const WAIT: u8 = 1;
const WAKE: u8 = 3;

fn fail(message: &str) -> ! {
    eprintln!("{}", message);
    process::exit(1);
}

fn skip(buf: &[u8], mut at: usize, count: u64) -> Result<usize, String> {
    for _ in 0..count {
        let _ = uleb(buf, &mut at)?;
    }
    Ok(at)
}

fn next_op(buf: &[u8], mut at: usize) -> Result<(u32, usize, u64), String> {
    let op = *buf
        .get(at)
        .ok_or_else(|| "unexpected end of wasm module".to_string())?;
    at += 1;
    if matches!(op, 0x02 | 0x03 | 0x04 | 0x0c | 0x0d | 0x10 | 0x12 | 0xd0 | 0xd2 | 0x3f | 0x40 | 0x41 | 0x42)
        || (0x20..=0x26).contains(&op)
    {
        return Ok((op as u32, skip(buf, at, 1)?, 0));
    }
    if matches!(op, 0x11 | 0x13) || (0x28..=0x3e).contains(&op) {
        return Ok((op as u32, skip(buf, at, 2)?, 0));
    }
    if op == 0x0e {
        let n = uleb(buf, &mut at)?;
        return Ok((op as u32, skip(buf, at, n + 1)?, 0));
    }
    if op == 0x1c {
        let n = uleb(buf, &mut at)?;
        return Ok((op as u32, skip(buf, at, n)?, 0));
    }
    if op == 0x43 {
        return Ok((op as u32, at + 4, 0));
    }
    if op == 0x44 {
        return Ok((op as u32, at + 8, 0));
    }
    if op == 0xfc {
        let sub = uleb(buf, &mut at)?;
        if sub > 17 {
            return Err(format!("unknown instruction fc {}", sub));
        }
        let count = match sub {
            8 | 10 | 12 | 14 => 2,
            value if value < 8 => 0,
            _ => 1,
        };
        return Ok((op as u32, skip(buf, at, count)?, 0));
    }
    if op == 0xfd {
        let sub = uleb(buf, &mut at)?;
        if sub <= 11 || matches!(sub, 92 | 93) {
            return Ok((op as u32, skip(buf, at, 2)?, 0));
        }
        if matches!(sub, 12 | 13) {
            return Ok((op as u32, at + 16, 0));
        }
        if (21..=34).contains(&sub) {
            return Ok((op as u32, at + 1, 0));
        }
        if (84..=91).contains(&sub) {
            return Ok((op as u32, skip(buf, at, 2)? + 1, 0));
        }
        return Ok((op as u32, at, 0));
    }
    if op == 0xfe {
        let sub = uleb(buf, &mut at)?;
        if sub == 3 {
            return Ok((0xfe00 | sub as u32, at + 1, 0));
        }
        at = skip(buf, at, 1)?;
        let offset = uleb(buf, &mut at)?;
        return Ok((0xfe00 | sub as u32, at, offset));
    }
    if op <= 0x01
        || matches!(op, 0x05 | 0x0b | 0x0f | 0x1a | 0x1b | 0xd1)
        || (0x45..=0xc4).contains(&op)
    {
        return Ok((op as u32, at, 0));
    }
    Err(format!("unknown instruction {:02x}", op))
}

fn world_sections(buf: &[u8]) -> Result<Vec<(u8, Vec<u8>)>, String> {
    if buf.len() < 8 || &buf[..8] != b"\0asm\x01\0\0\0" {
        return Err("not a WebAssembly module".to_string());
    }
    let mut at = 8usize;
    let mut out = Vec::new();
    while at < buf.len() {
        let kind = buf[at];
        let mut size_at = at + 1;
        let size = uleb(buf, &mut size_at)? as usize;
        let start = size_at;
        let end = start
            .checked_add(size)
            .ok_or_else(|| "wasm section size overflow".to_string())?;
        if end > buf.len() {
            return Err("wasm section extends past end of module".to_string());
        }
        out.push((kind, buf[start..end].to_vec()));
        at = end;
    }
    Ok(out)
}

fn read_imports(body: &[u8]) -> Result<(usize, usize, usize), String> {
    let mut at = 0usize;
    let count = uleb(body, &mut at)?;
    let mut functions = 0u64;
    let mut seek: Option<u64> = None;
    let mut flags: Option<usize> = None;
    for _ in 0..count {
        let mut names: Vec<Vec<u8>> = Vec::new();
        for _ in 0..2 {
            let size = uleb(body, &mut at)? as usize;
            let end = at
                .checked_add(size)
                .ok_or_else(|| "import name length overflow".to_string())?;
            if end > body.len() {
                return Err("import name extends past end of section".to_string());
            }
            names.push(body[at..end].to_vec());
            at = end;
        }
        let kind = *body
            .get(at)
            .ok_or_else(|| "unexpected end of import section".to_string())?;
        at += 1;
        if kind == 0 {
            if names[0].as_slice() == b"wasi_snapshot_preview1" && names[1].as_slice() == b"fd_seek"
            {
                seek = Some(functions);
            }
            functions += 1;
            at = skip(body, at, 1)?;
        } else if kind == 2 {
            flags = Some(at);
            let flag = *body
                .get(at)
                .ok_or_else(|| "unexpected end of import section".to_string())?;
            at = skip(body, at + 1, if flag & 1 != 0 { 2 } else { 1 })?;
        } else {
            return Err(format!("unexpected import kind {}", kind));
        }
    }
    let seek = match seek {
        Some(value) => value,
        None => return Err("the world module is not the threaded build this rewrite expects".to_string()),
    };
    let flags = match flags {
        Some(value) => value,
        None => return Err("the world module is not the threaded build this rewrite expects".to_string()),
    };
    if *body
        .get(flags)
        .ok_or_else(|| "import flags out of range".to_string())?
        != 3
    {
        return Err("the world module is not the threaded build this rewrite expects".to_string());
    }
    Ok((functions as usize, seek as usize, flags))
}

fn leb(mut value: u64, width: usize) -> Vec<u8> {
    let mut out = Vec::new();
    loop {
        let byte = (value & 0x7f) as u8;
        value >>= 7;
        if value != 0 || out.len() + 1 < width {
            out.push(byte | 0x80);
        } else {
            out.push(byte);
            return out;
        }
    }
}

fn sleb(mut value: i64) -> Vec<u8> {
    let mut out = Vec::new();
    loop {
        let byte = (value & 0x7f) as u8;
        value >>= 7;
        if value == 0 && byte & 0x40 == 0 {
            out.push(byte);
            return out;
        }
        out.push(byte | 0x80);
    }
}

fn has_atomic_op(body: &[u8]) -> bool {
    body.windows(2)
        .any(|pair| matches!(pair, [0xfe, 0x00] | [0xfe, 0x01] | [0xfe, 0x02]))
}

fn wrapper_lookup(
    wrappers: &mut Vec<(u8, u64)>,
    map: &mut HashMap<(u8, u64), u64>,
    kind: u8,
    offset: u64,
    base: u64,
) -> u64 {
    if let Some(index) = map.get(&(kind, offset)) {
        return base + *index;
    }
    let index = wrappers.len() as u64;
    wrappers.push((kind, offset));
    map.insert((kind, offset), index);
    base + index
}

pub fn patch(module: &[u8]) -> Result<(Vec<u8>, usize, usize), String> {
    let sections = world_sections(module)?;
    let mut part_kinds: Vec<u8> = Vec::new();
    let mut by_kind: HashMap<u8, Vec<u8>> = HashMap::new();
    for (kind, body) in sections {
        if kind != 0 {
            part_kinds.push(kind);
            by_kind.insert(kind, body);
        }
    }

    let import_body = by_kind
        .get(&2)
        .ok_or_else(|| "missing import section".to_string())?
        .clone();
    let (imported, seek, flags) = read_imports(&import_body)?;
    let start = match by_kind.get(&8) {
        Some(body) => {
            let mut at = 0usize;
            Some(uleb(body, &mut at)?)
        }
        None => None,
    };

    let type_body = by_kind
        .get(&1)
        .ok_or_else(|| "missing type section".to_string())?
        .clone();
    let mut types_at = 0usize;
    let types = uleb(&type_body, &mut types_at)?;
    let wait_type = types;
    let wake_type = types + 1;

    let func_body = by_kind
        .get(&3)
        .ok_or_else(|| "missing function section".to_string())?
        .clone();
    let mut defined_at = 0usize;
    let defined = uleb(&func_body, &mut defined_at)?;

    let original = by_kind
        .get(&10)
        .ok_or_else(|| "missing code section".to_string())?
        .clone();
    let mut code = original.clone();
    let mut at = 0usize;
    let count = uleb(&original, &mut at)?;
    let code_at = at;
    let mut wrappers: Vec<(u8, u64)> = Vec::new();
    let mut wrapper_map: HashMap<(u8, u64), u64> = HashMap::new();
    let base = imported as u64 + defined;
    let mut waits = 0usize;
    let mut wakes = 0usize;

    for index in (imported as u64)..(imported as u64 + count) {
        let size = uleb(&original, &mut at)? as usize;
        let body_at = at;
        let end = body_at
            .checked_add(size)
            .ok_or_else(|| "function body length overflow".to_string())?;
        if end > original.len() {
            return Err("function body extends past end of code section".to_string());
        }
        at = end;
        let body = &original[body_at..end];
        if start == Some(index) || !has_atomic_op(body) {
            continue;
        }
        let mut pos = body_at;
        let groups = uleb(&original, &mut pos)?;
        for _ in 0..groups {
            pos = skip(&original, pos, 1)? + 1;
        }
        while pos < end {
            let here = pos;
            let (op, next_pos, offset) = next_op(&original, pos)?;
            pos = next_pos;
            if op == 0xfe02 {
                return Err("memory.atomic.wait64 is not supported".to_string());
            }
            if op != 0xfe00 && op != 0xfe01 {
                continue;
            }
            let target = wrapper_lookup(
                &mut wrappers,
                &mut wrapper_map,
                if op == 0xfe01 { WAIT } else { WAKE },
                offset,
                base,
            );
            let width = pos.saturating_sub(here).saturating_sub(1).min(5);
            let call_leb = leb(target, width);
            let mut call = Vec::with_capacity(1 + call_leb.len());
            call.push(0x10);
            call.extend_from_slice(&call_leb);
            if call.len() > pos - here {
                return Err("no room for the call".to_string());
            }
            code[here..pos].fill(0x01);
            code[here..here + call.len()].copy_from_slice(&call);
            if op == 0xfe01 {
                waits += 1;
            } else {
                wakes += 1;
            }
        }
        if pos != end {
            return Err(format!("function {} did not decode", index));
        }
    }

    let mut bodies = Vec::new();
    for &(kind, offset) in &wrappers {
        let mut body = Vec::new();
        body.push(0x00);
        body.extend_from_slice(&[0x20, 0x00]);
        if offset != 0 {
            body.push(0x41);
            body.extend_from_slice(&sleb(offset as i64));
            body.push(0x6a);
        }
        if kind == WAIT {
            body.extend_from_slice(&[0x20, 0x02, 0x20, 0x01]);
        } else {
            body.extend_from_slice(&[0x20, 0x01, 0xad, 0x41, 0x00]);
        }
        body.push(0x41);
        body.extend_from_slice(&sleb(kind as i64));
        body.push(0x10);
        body.extend_from_slice(&leb(seek as u64, 0));
        body.push(0x0b);
        bodies.extend_from_slice(&leb(body.len() as u64, 0));
        bodies.extend_from_slice(&body);
    }

    let mut new_types = Vec::new();
    new_types.extend_from_slice(&leb(types + 2, 0));
    new_types.extend_from_slice(&type_body[types_at..]);
    new_types.extend_from_slice(&[0x60, 0x03, 0x7f, 0x7f, 0x7e, 0x01, 0x7f]);
    new_types.extend_from_slice(&[0x60, 0x02, 0x7f, 0x7f, 0x01, 0x7f]);
    by_kind.insert(1, new_types);

    let mut new_import = import_body.clone();
    if flags >= new_import.len() {
        return Err("import flags out of range".to_string());
    }
    new_import[flags] = 0x01;
    by_kind.insert(2, new_import);

    let mut new_func = Vec::new();
    new_func.extend_from_slice(&leb(defined + wrappers.len() as u64, 0));
    new_func.extend_from_slice(&func_body[defined_at..]);
    for &(kind, _) in &wrappers {
        new_func.extend_from_slice(&leb(
            if kind == WAIT { wait_type } else { wake_type },
            0,
        ));
    }
    by_kind.insert(3, new_func);

    let mut new_code = Vec::new();
    new_code.extend_from_slice(&leb(count + wrappers.len() as u64, 0));
    new_code.extend_from_slice(&code[code_at..]);
    new_code.extend_from_slice(&bodies);
    by_kind.insert(10, new_code);

    let mut out = Vec::with_capacity(module.len());
    out.extend_from_slice(&module[..8]);
    for kind in &part_kinds {
        let body = by_kind
            .get(kind)
            .ok_or_else(|| format!("missing section {}", kind))?;
        out.push(*kind);
        out.extend_from_slice(&leb(body.len() as u64, 0));
        out.extend_from_slice(body);
    }
    println!("world module: {} waits and {} wakes rewritten", waits, wakes);
    Ok((out, waits, wakes))
}

fn main() {
    let argv: Vec<String> = env::args().collect();
    if argv.len() != 3 {
        fail(DOC);
    }
    let module = fs::read(&argv[1]).unwrap_or_else(|err| fail(&format!("{}: {}", argv[1], err)));
    let (patched, _, _) = patch(&module).unwrap_or_else(|err| fail(&err));
    fs::write(&argv[2], &patched).unwrap_or_else(|err| fail(&format!("{}: {}", argv[2], err)));
}