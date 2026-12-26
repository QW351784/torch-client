#![allow(dead_code)]
//! Shared parser helpers for Torch's standalone Rust wasm tools.
//!
//! Kept dependency-free so `tools/rs_tool.sh` can compile each tool directly
//! with `rustc`; the module is included by the sibling `wasm_*.rs` tools.

pub const FUNCREF: u8 = 0x70;
pub const EXTERNREF: u8 = 0x6f;
pub const GROWN_TABLE: &str = "__wbindgen_externrefs";
pub const REQUIRED_EXPORTS: [&str; 5] = [
    "start_web",
    "take_web_assets",
    "asset_cache_key",
    "seed_mod_file",
    "stored_assets_loaded",
];

pub fn element_name(element: u8) -> String {
    match element {
        FUNCREF => "funcref".to_string(),
        EXTERNREF => "externref".to_string(),
        other => format!("0x{:x}", other),
    }
}

#[derive(Clone, Copy)]
pub struct Section {
    pub kind: u8,
    pub start: usize,
    pub body: usize,
    pub size: usize,
    pub end: usize,
}

pub fn uleb(data: &[u8], at: &mut usize) -> Result<u64, String> {
    let mut result: u64 = 0;
    let mut shift: u32 = 0;
    loop {
        let byte = *data
            .get(*at)
            .ok_or_else(|| "unexpected end of wasm module".to_string())?;
        *at += 1;
        result |= ((byte & 0x7f) as u64) << shift;
        if byte & 0x80 == 0 {
            return Ok(result);
        }
        shift += 7;
        if shift >= 64 {
            return Err("wasm LEB128 integer too long".to_string());
        }
    }
}

pub fn sections(data: &[u8]) -> Result<Vec<Section>, String> {
    if data.len() < 4 || &data[..4] != b"\0asm" {
        return Err("not a wasm module".to_string());
    }
    let mut at = 8usize.min(data.len());
    let mut out = Vec::new();
    while at < data.len() {
        let start = at;
        let kind = data[at];
        at += 1;
        let size = uleb(data, &mut at)? as usize;
        let body = at;
        let end = body
            .checked_add(size)
            .ok_or_else(|| "wasm section size overflow".to_string())?;
        if end > data.len() {
            return Err("wasm section extends past end of module".to_string());
        }
        at = end;
        out.push(Section {
            kind,
            start,
            body,
            size,
            end,
        });
    }
    Ok(out)
}

pub fn data_ranges(module: &[u8]) -> Result<Vec<(usize, usize)>, String> {
    let mut out = Vec::new();
    for section in sections(module)? {
        if section.kind != 11 {
            continue;
        }
        let mut at = section.body;
        let count = uleb(module, &mut at)?;
        for _ in 0..count {
            let flags = uleb(module, &mut at)?;
            if flags == 0 || flags == 2 {
                if flags == 2 {
                    let _memory = uleb(module, &mut at)?;
                }
                loop {
                    match module.get(at) {
                        Some(0x0b) => break,
                        Some(_) => at += 1,
                        None => return Err("unexpected end of data section".to_string()),
                    }
                }
                at += 1;
            }
            let length = uleb(module, &mut at)? as usize;
            let end = at
                .checked_add(length)
                .ok_or_else(|| "data segment length overflow".to_string())?;
            if end > module.len() {
                return Err("data segment extends past end of module".to_string());
            }
            out.push((at, end));
            at = end;
        }
        if at != section.end {
            return Err("the data section did not parse; refusing to edit it".to_string());
        }
    }
    Ok(out)
}

pub fn name_section(data: &[u8]) -> Result<Option<&[u8]>, String> {
    for section in sections(data)? {
        if section.kind != 0 {
            continue;
        }
        let mut at = section.body;
        let length = uleb(data, &mut at)? as usize;
        let end = at
            .checked_add(length)
            .ok_or_else(|| "custom section name length overflow".to_string())?;
        if end > data.len() {
            return Err("custom section name extends past end of module".to_string());
        }
        if &data[at..end] == b"name" {
            return Ok(Some(&data[end..section.end]));
        }
    }
    Ok(None)
}

pub fn function_names(payload: &[u8]) -> Result<Vec<(u32, String)>, String> {
    let mut out = Vec::new();
    let mut at = 0usize;
    while at < payload.len() {
        let sub = payload[at];
        at += 1;
        let size = uleb(payload, &mut at)? as usize;
        let end = at
            .checked_add(size)
            .ok_or_else(|| "name subsection size overflow".to_string())?;
        if end > payload.len() {
            return Err("name subsection extends past end".to_string());
        }
        if sub != 1 {
            at = end;
            continue;
        }
        let count = uleb(payload, &mut at)?;
        for _ in 0..count {
            let index = uleb(payload, &mut at)? as u32;
            let length = uleb(payload, &mut at)? as usize;
            let name_end = at
                .checked_add(length)
                .ok_or_else(|| "function name length overflow".to_string())?;
            if name_end > end {
                return Err("function name extends past subsection".to_string());
            }
            let name = String::from_utf8_lossy(&payload[at..name_end]).into_owned();
            at = name_end;
            out.push((index, name));
        }
        return Ok(out);
    }
    Ok(out)
}

pub fn name_at(module: &[u8], at: &mut usize) -> Result<String, String> {
    let length = uleb(module, at)? as usize;
    let end = at
        .checked_add(length)
        .ok_or_else(|| "wasm name length overflow".to_string())?;
    let bytes = module
        .get(*at..end)
        .ok_or_else(|| "wasm name extends past end of module".to_string())?;
    *at = end;
    Ok(String::from_utf8_lossy(bytes).into_owned())
}

pub fn tables(module: &[u8]) -> Result<Vec<(u8, u64, Option<u64>)>, String> {
    let mut imported = Vec::new();
    let mut defined = Vec::new();
    for section in sections(module)? {
        if section.kind == 2 {
            let mut at = section.body;
            let count = uleb(module, &mut at)?;
            for _ in 0..count {
                let _module = name_at(module, &mut at)?;
                let _field = name_at(module, &mut at)?;
                let what = *module
                    .get(at)
                    .ok_or_else(|| "unexpected end of import section".to_string())?;
                at += 1;
                match what {
                    0x00 => {
                        let _index = uleb(module, &mut at)?;
                    }
                    0x01 => {
                        let element = *module
                            .get(at)
                            .ok_or_else(|| "unexpected end of table type".to_string())?;
                        at += 1;
                        let flags = uleb(module, &mut at)?;
                        let low = uleb(module, &mut at)?;
                        let mut high = None;
                        if flags & 1 != 0 {
                            high = Some(uleb(module, &mut at)?);
                        }
                        imported.push((element, low, high));
                    }
                    0x02 => {
                        let flags = uleb(module, &mut at)?;
                        let _low = uleb(module, &mut at)?;
                        if flags & 1 != 0 {
                            let _high = uleb(module, &mut at)?;
                        }
                    }
                    0x03 => {
                        at += 1;
                        at += 1;
                    }
                    other => return Err(format!("unknown import kind {}", other)),
                }
            }
        } else if section.kind == 4 {
            let mut at = section.body;
            let count = uleb(module, &mut at)?;
            for _ in 0..count {
                let element = *module
                    .get(at)
                    .ok_or_else(|| "unexpected end of table section".to_string())?;
                at += 1;
                let flags = uleb(module, &mut at)?;
                let low = uleb(module, &mut at)?;
                let mut high = None;
                if flags & 1 != 0 {
                    high = Some(uleb(module, &mut at)?);
                }
                defined.push((element, low, high));
            }
        }
    }
    imported.extend(defined);
    Ok(imported)
}

pub fn exports(module: &[u8]) -> Result<Vec<(String, u8, u64)>, String> {
    let mut out = Vec::new();
    for section in sections(module)? {
        if section.kind != 7 {
            continue;
        }
        let mut at = section.body;
        let count = uleb(module, &mut at)?;
        for _ in 0..count {
            let label = name_at(module, &mut at)?;
            let what = *module
                .get(at)
                .ok_or_else(|| "unexpected end of export section".to_string())?;
            at += 1;
            let index = uleb(module, &mut at)?;
            out.push((label, what, index));
        }
    }
    Ok(out)
}

pub fn find_export<'a>(
    exports: &'a [(String, u8, u64)],
    name: &str,
) -> Option<&'a (String, u8, u64)> {
    exports.iter().rev().find(|(label, _, _)| label == name)
}

pub fn leb(mut value: u64) -> Vec<u8> {
    let mut out = Vec::new();
    loop {
        let byte = (value & 0x7f) as u8;
        value >>= 7;
        if value != 0 {
            out.push(byte | 0x80);
        } else {
            out.push(byte);
            return out;
        }
    }
}

pub fn comma_number(value: usize) -> String {
    let digits = value.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    let first = digits.len() % 3;
    if first > 0 {
        out.push_str(&digits[..first]);
    }
    let mut at = first;
    while at < digits.len() {
        if !out.is_empty() {
            out.push(',');
        }
        out.push_str(&digits[at..at + 3]);
        at += 3;
    }
    out
}