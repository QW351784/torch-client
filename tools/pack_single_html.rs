//! Pack a built web site into one self-contained HTML file.
//!
//!     tools/rs_tool.sh pack_single_html [site] [out]
//!
//! Ported from `tools/pack_single_html.py`; uses `gzip -dc` to decompress
//! `.wasm.gz` inputs and `xz` (liblzma) with the same LZMA1 filter settings to
//! create the embedded archive so the output matches the Python tool byte for
//! byte.

#[path = "world_wasm.rs"]
mod world_wasm;

use std::collections::HashMap;
use std::env;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{self, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

const FORBIDDEN: [u8; 3] = [0x00, 0x0d, 0x3c];
const CP1252_HIGH: &str = "\u{20ac}\u{81}\u{201a}\u{192}\u{201e}\u{2026}\u{2020}\u{2021}\u{2c6}\u{2030}\u{160}\u{2039}\u{152}\u{8d}\u{17d}\u{8f}\u{90}\u{2018}\u{2019}\u{201c}\u{201d}\u{2022}\u{2013}\u{2014}\u{2dc}\u{2122}\u{161}\u{203a}\u{153}\u{9d}\u{17e}\u{178}";

const BOOT: &str = r####"<script>
window.__ready = (async () => {
  const fill = document.getElementById("fill"), pct = document.getElementById("pct");
  document.getElementById("label").textContent = "unpacking the client...";
  const el = document.getElementById("packed");
  let text = el.textContent;
  el.remove();
  if (text.indexOf("\ufffd") >= 0) {
    const open = 'id="packed">';
    const page = await fetch(location.href, { cache: "force-cache" }).then((r) => r.arrayBuffer()).catch(() => null);
    const all = page === null ? "" : new TextDecoder("windows-1252").decode(page);
    const at = all.indexOf(open);
    if (at < 0) {
      throw new Error("this page was read as UTF-8 and could not be fetched again; download it and open it from disk");
    }
    text = all.slice(at + open.length, all.indexOf("<", at + open.length));
  }
  const packed = new Uint8Array(%(size)d);
  const hi = %(high)s, inv = new Uint8Array(0x2123), tab = %(table)s;
  for (let b = 128; b < 160; b++) inv[b] = b;
  for (let b = 0; b < 256; b++) inv[b < 128 || b >= 160 ? b : hi.charCodeAt(b - 128)] = b;
  let j = 0;
  for (let i = 0; i < text.length; i++) {
    let b = inv[text.charCodeAt(i)];
    if (b === %(esc)d) b = tab[inv[text.charCodeAt(++i)] - 65];
    packed[j++] = b;
  }
  if (j !== packed.length) throw new Error(`unpacked ${j} of ${packed.length} bytes`);

  const src = %(decoder)s + `
self.onmessage = (e) => {
  const out = lzmaDecode(new Uint8Array(e.data), (a, b) => postMessage([a, b]));
  postMessage(out, [out.buffer]);
};`;
  const raw = await new Promise((resolve, reject) => {
    const w = new Worker(URL.createObjectURL(new Blob([src], { type: "text/javascript" })));
    w.onmessage = (e) => {
      if (Array.isArray(e.data)) {
        const p = Math.round((e.data[0] / e.data[1]) * 100);
        fill.style.width = `${p}%`;
        pct.textContent = `${p}%`;
      } else {
        w.terminate();
        resolve(e.data);
      }
    };
    w.onerror = (e) => { w.terminate(); reject(new Error(e.message || "the unpack worker failed")); };
    w.postMessage(packed.buffer, [packed.buffer]);
  });
  const lengths = new DataView(raw.buffer);
  const glueLen = lengths.getUint32(0, true), wasmLen = lengths.getUint32(4, true);
  const glue = new TextDecoder().decode(raw.subarray(8, 8 + glueLen));
  const bytes = raw.subarray(8 + glueLen, 8 + glueLen + wasmLen);
  const WASM_NAME = %(wasm_name)s;

  const blobUrl = (t) => URL.createObjectURL(new Blob([t], { type: "text/javascript" }));
  window.__glueUrl = blobUrl(glue);
  const workerUrl = %(worker)s;
  const workerBlob = workerUrl === null ? null : blobUrl(workerUrl.split(%(glue_ref)s).join(window.__glueUrl));

  // The Seed Cracker's worker script and search module, with `seed_cracker`
  // (`src/modules/seed_cracker/pool.rs`). The module is small enough to carry
  // as base64 outside the LZMA stream.
  const seedWorker = %(seed_worker)s;
  const seedWasm = %(seed_wasm)s;
  const SEED_WASM_NAME = %(seed_wasm_name)s;
  const seedBytes = seedWasm === null ? null : Uint8Array.from(atob(seedWasm), (c) => c.charCodeAt(0));

  const wasmResponse = (b) => Promise.resolve(new Response(b.slice().buffer, {
    status: 200,
    headers: { "content-length": String(b.length), "content-type": "application/wasm" },
  }));
  const realFetch = window.fetch.bind(window);
  window.fetch = (input, init) => {
    const url = typeof input === "string" ? input : input.url;
    if (url.endsWith(WASM_NAME)) return wasmResponse(bytes);
    if (seedBytes !== null && url.endsWith(SEED_WASM_NAME)) return wasmResponse(seedBytes);
    return realFetch(input, init);
  };

  // Each worker script the page names, by the name it asks for.
  const workers = new Map();
  if (workerBlob !== null) workers.set(%(worker_ref)s, workerBlob);
  if (seedWorker !== null) workers.set(%(seed_worker_ref)s, blobUrl(seedWorker));
  const RealWorker = window.Worker;
%(world_page)s
  const worldWorker = %(world_worker)s;
  // `WebAssembly.Suspending` is what lets the world's threads share a worker.
  // Without it the page stays unisolated, and the client's Singleplayer button
  // points at the website instead.
  let WorldWorker = null;
  if (worldWorker !== null && "Suspending" in WebAssembly && "promising" in WebAssembly) {
    const module = new Blob([raw.subarray(8 + glueLen + wasmLen)], { type: "application/wasm" });
    WorldWorker = worldRun(blobUrl(worldWorker), module, RealWorker);
  }
  if (workers.size > 0 || WorldWorker !== null) {
    window.Worker = class extends RealWorker {
      constructor(url, options) {
        if (WorldWorker !== null && String(url) === %(world_worker_ref)s) return new WorldWorker();
        super(workers.get(String(url)) ?? url, options);
      }
    };
  }
})();
window.__ready.catch((e) => {
  document.getElementById("label").textContent = `failed to unpack:\n\n${e}`;
});
</script>
"####;

fn fail(message: &str) -> ! {
    eprintln!("{}", message);
    process::exit(1);
}

fn repo_root() -> PathBuf {
    if let Ok(root) = env::var("TORCH_ROOT") {
        if !root.is_empty() {
            return PathBuf::from(root);
        }
    }
    env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
}

fn read_text(path: &Path) -> String {
    fs::read_to_string(path).unwrap_or_else(|err| fail(&format!("{}: {}", path.display(), err)))
}

fn json_string(text: &str) -> String {
    let mut out = String::from("\"");
    for ch in text.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0c}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c if (c as u32) < 0x7f => out.push(c),
            c => {
                let value = c as u32;
                if value <= 0xffff {
                    out.push_str(&format!("\\u{:04x}", value));
                } else {
                    let rest = value - 0x10000;
                    let high = 0xd800 + (rest >> 10);
                    let low = 0xdc00 + (rest & 0x3ff);
                    out.push_str(&format!("\\u{:04x}\\u{:04x}", high, low));
                }
            }
        }
    }
    out.push('"');
    out = out.replace("</", "<\\/");
    out = out.replace('\u{2028}', "\\u2028");
    out = out.replace('\u{2029}', "\\u2029");
    out
}

fn js_string_opt(value: &Option<String>) -> String {
    match value {
        Some(text) => json_string(text),
        None => "null".to_string(),
    }
}

fn json_int_list(values: &[u8]) -> String {
    let parts: Vec<String> = values.iter().map(|value| value.to_string()).collect();
    format!("[{}]", parts.join(", "))
}

static TEMP_COUNTER: AtomicUsize = AtomicUsize::new(0);

fn gzip_decompress(path: &Path) -> Vec<u8> {
    let output = Command::new("gzip")
        .arg("-dc")
        .arg(path)
        .output()
        .unwrap_or_else(|err| fail(&format!("failed to run gzip: {}", err)));
    if !output.status.success() {
        fail(&format!(
            "gzip failed for {}: {}",
            path.display(),
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    output.stdout
}

fn compress(glue: &str, wasm: &[u8], world: &[u8]) -> Vec<u8> {
    let g = glue.as_bytes();
    let mut raw = Vec::with_capacity(8 + g.len() + wasm.len() + world.len());
    raw.extend_from_slice(&(g.len() as u32).to_le_bytes());
    raw.extend_from_slice(&(wasm.len() as u32).to_le_bytes());
    raw.extend_from_slice(g);
    raw.extend_from_slice(wasm);
    raw.extend_from_slice(world);

    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let serial = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let temp_path = env::temp_dir().join(format!(
        "torch-pack-single-{}-{}-{}.bin",
        process::id(),
        stamp,
        serial
    ));
    if let Err(err) = fs::write(&temp_path, &raw) {
        fail(&format!("{}: {}", temp_path.display(), err));
    }

    let output = Command::new("xz")
        .arg("--format=lzma")
        .arg("--lzma1=preset=9e,lc=4,lp=0,pb=0,nice=273,mf=bt4,depth=0")
        .arg("-c")
        .arg(&temp_path)
        .stdin(Stdio::null())
        .output();
    let _ = fs::remove_file(&temp_path);
    let output = output.unwrap_or_else(|err| fail(&format!("failed to run xz: {}", err)));
    if !output.status.success() {
        fail(&format!(
            "xz failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    let mut packed = output.stdout;
    if packed.len() < 13 {
        fail("xz produced a truncated lzma stream");
    }
    packed[5..13].copy_from_slice(&(raw.len() as u64).to_le_bytes());
    packed
}

fn escape(packed: &[u8]) -> (Vec<u8>, u8, Vec<u8>) {
    let mut counts = [0usize; 256];
    for &byte in packed {
        counts[byte as usize] += 1;
    }
    let mut esc: Option<u8> = None;
    let mut best = usize::MAX;
    for value in 1u16..=255 {
        let byte = value as u8;
        if FORBIDDEN.contains(&byte) || (0x41..=0x44).contains(&byte) {
            continue;
        }
        let count = counts[byte as usize];
        if count < best {
            best = count;
            esc = Some(byte);
        }
    }
    let esc = esc.unwrap_or_else(|| fail("no escape byte available"));
    let mut body = Vec::with_capacity(packed.len() + packed.len() / 16);
    for &byte in packed {
        if byte == esc {
            body.push(esc);
            body.push(0x41 + 3);
        } else if byte == 0x00 {
            body.push(esc);
            body.push(0x41);
        } else if byte == 0x0d {
            body.push(esc);
            body.push(0x42);
        } else if byte == 0x3c {
            body.push(esc);
            body.push(0x43);
        } else {
            body.push(byte);
        }
    }
    let table = vec![0u8, 0x0d, 0x3c, esc];
    (body, esc, table)
}

fn is_word_char(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}

fn escape_ascii(text: &str, in_script: bool) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        let code = ch as u32;
        if code < 128 {
            out.push(ch);
        } else if in_script {
            out.push_str(&format!("\\u{:04x}", code));
        } else {
            out.push_str(&format!("&#{};", code));
        }
    }
    out
}

fn find_script_segment(text: &str, from: usize) -> Option<(usize, usize)> {
    let mut search = from;
    while let Some(rel) = text[search..].find("<script") {
        let start = search + rel;
        let name_end = start + 7;
        if name_end < text.len() {
            if let Some(ch) = text[name_end..].chars().next() {
                if is_word_char(ch) {
                    search = start + 1;
                    continue;
                }
            }
        }
        let open_end = match text[name_end..].find('>') {
            Some(offset) => name_end + offset + 1,
            None => return None,
        };
        let close_rel = match text[open_end..].find("</script>") {
            Some(offset) => offset,
            None => return None,
        };
        return Some((start, open_end + close_rel + "</script>".len()));
    }
    None
}

fn ascii_page(page: &str) -> String {
    let mut out = String::with_capacity(page.len());
    let mut at = 0usize;
    while let Some((start, end)) = find_script_segment(page, at) {
        out.push_str(&escape_ascii(&page[at..start], false));
        out.push_str(&escape_ascii(&page[start..end], true));
        at = end;
    }
    out.push_str(&escape_ascii(&page[at..], false));
    out
}

fn skip_ws_chars(chars: &[char], mut at: usize) -> usize {
    while at < chars.len() && chars[at].is_whitespace() {
        at += 1;
    }
    at
}

fn starts_with_chars(chars: &[char], at: usize, needle: &str) -> bool {
    let needle_chars: Vec<char> = needle.chars().collect();
    at + needle_chars.len() <= chars.len() && chars[at..at + needle_chars.len()] == needle_chars[..]
}

fn strip_export_prefixes(body: &str) -> String {
    let chars: Vec<char> = body.chars().collect();
    let len = chars.len();
    let mut out = String::with_capacity(body.len());
    let mut at = 0usize;
    while at < len {
        if (at == 0 || chars[at - 1] == '\n')
            && starts_with_chars(&chars, at, "export")
            && at + 6 < len
            && chars[at + 6].is_whitespace()
        {
            let mut next = at + 6;
            while next < len && chars[next].is_whitespace() {
                next += 1;
            }
            at = next;
            continue;
        }
        out.push(chars[at]);
        at += 1;
    }
    out
}

fn export_names(body: &str) -> Vec<String> {
    let chars: Vec<char> = body.chars().collect();
    let len = chars.len();
    let mut names = Vec::new();
    let mut at = 0usize;
    while at < len {
        if (at == 0 || chars[at - 1] == '\n')
            && starts_with_chars(&chars, at, "export")
            && at + 6 < len
            && chars[at + 6].is_whitespace()
        {
            let mut j = skip_ws_chars(&chars, at + 6);
            if starts_with_chars(&chars, j, "async")
                && j + 5 < len
                && chars[j + 5].is_whitespace()
            {
                j = skip_ws_chars(&chars, j + 5);
            }
            let mut matched_kind = false;
            if starts_with_chars(&chars, j, "function") {
                j += 8;
                if j < len && chars[j] == '*' {
                    j += 1;
                }
                matched_kind = true;
            } else {
                for keyword in ["const", "let", "var", "class"] {
                    if starts_with_chars(&chars, j, keyword) {
                        j += keyword.len();
                        matched_kind = true;
                        break;
                    }
                }
            }
            if matched_kind && j < len && chars[j].is_whitespace() {
                let mut k = skip_ws_chars(&chars, j);
                if k < len {
                    let first = chars[k];
                    if first.is_ascii_alphabetic() || first == '_' || first == '$' {
                        let start = k;
                        k += 1;
                        while k < len
                            && (chars[k].is_alphanumeric() || chars[k] == '_' || chars[k] == '$')
                        {
                            k += 1;
                        }
                        names.push(chars[start..k].iter().collect());
                    }
                }
            }
        }
        at += 1;
    }
    names
}

fn inline_body(path: &str, site: &Path, inlined: &mut HashMap<String, Vec<String>>) -> String {
    if inlined.contains_key(path) {
        return String::new();
    }
    let body = read_text(&site.join(path));
    let names = export_names(&body);
    let stripped = strip_export_prefixes(&body);
    inlined.insert(path.to_string(), names);
    format!("{}\n", stripped)
}

fn match_named_import(chars: &[char], pos: usize) -> Option<(usize, String)> {
    let len = chars.len();
    if !starts_with_chars(chars, pos, "import") {
        return None;
    }
    let mut j = skip_ws_chars(chars, pos + 6);
    if j >= len || chars[j] != '{' {
        return None;
    }
    j += 1;
    while j < len && chars[j] != '}' {
        j += 1;
    }
    if j >= len {
        return None;
    }
    j += 1;
    j = skip_ws_chars(chars, j);
    if !starts_with_chars(chars, j, "from") {
        return None;
    }
    j = skip_ws_chars(chars, j + 4);
    if j >= len || (chars[j] != '\'' && chars[j] != '"') {
        return None;
    }
    j += 1;
    let path_start = j;
    while j < len && chars[j] != '\'' && chars[j] != '"' {
        j += 1;
    }
    if j >= len || j == path_start {
        return None;
    }
    let path: String = chars[path_start..j].iter().collect();
    if !path.starts_with("./snippets/") {
        return None;
    }
    j += 1;
    if j < len && chars[j] == ';' {
        j += 1;
    }
    let mut last_newline: Option<usize> = None;
    while j < len && chars[j].is_whitespace() {
        if chars[j] == '\n' {
            last_newline = Some(j);
        }
        j += 1;
    }
    match last_newline {
        Some(position) => Some((position + 1, path)),
        None => None,
    }
}

fn match_namespace_import(chars: &[char], pos: usize) -> Option<(usize, String, String)> {
    let len = chars.len();
    if !starts_with_chars(chars, pos, "import") {
        return None;
    }
    let mut j = skip_ws_chars(chars, pos + 6);
    if j >= len || chars[j] != '*' {
        return None;
    }
    j = skip_ws_chars(chars, j + 1);
    if !starts_with_chars(chars, j, "as") {
        return None;
    }
    j += 2;
    if j >= len || !chars[j].is_whitespace() {
        return None;
    }
    j = skip_ws_chars(chars, j);
    let alias_start = j;
    while j < len && (chars[j].is_alphanumeric() || chars[j] == '_') {
        j += 1;
    }
    if j == alias_start {
        return None;
    }
    let alias: String = chars[alias_start..j].iter().collect();
    if j >= len || !chars[j].is_whitespace() {
        return None;
    }
    j = skip_ws_chars(chars, j);
    if !starts_with_chars(chars, j, "from") {
        return None;
    }
    j = skip_ws_chars(chars, j + 4);
    if j >= len || (chars[j] != '\'' && chars[j] != '"') {
        return None;
    }
    j += 1;
    let path_start = j;
    while j < len && chars[j] != '\'' && chars[j] != '"' {
        j += 1;
    }
    if j >= len || j == path_start {
        return None;
    }
    let path: String = chars[path_start..j].iter().collect();
    if !path.starts_with("./snippets/") {
        return None;
    }
    j += 1;
    if j < len && chars[j] == ';' {
        j += 1;
    }
    let mut last_newline: Option<usize> = None;
    while j < len && chars[j].is_whitespace() {
        if chars[j] == '\n' {
            last_newline = Some(j);
        }
        j += 1;
    }
    match last_newline {
        Some(position) => Some((position + 1, alias, path)),
        None => None,
    }
}

fn inline_glue(glue: &str, site: &Path) -> String {
    let mut inlined: HashMap<String, Vec<String>> = HashMap::new();

    // Pass 1: `import { ... } from './snippets/...'`
    let chars: Vec<char> = glue.chars().collect();
    let mut first = String::with_capacity(glue.len());
    let mut at = 0usize;
    while at < chars.len() {
        if at == 0 || chars[at - 1] == '\n' {
            if let Some((end, path)) = match_named_import(&chars, at) {
                first.push_str(&inline_body(&path, site, &mut inlined));
                at = end;
                continue;
            }
        }
        first.push(chars[at]);
        at += 1;
    }

    // Pass 2: `import * as name from './snippets/...'`
    let chars: Vec<char> = first.chars().collect();
    let mut second = String::with_capacity(first.len());
    let mut at = 0usize;
    while at < chars.len() {
        if at == 0 || chars[at - 1] == '\n' {
            if let Some((end, alias, path)) = match_namespace_import(&chars, at) {
                let body = inline_body(&path, site, &mut inlined);
                let names = inlined
                    .get(&path)
                    .map(|names| names.join(", "))
                    .unwrap_or_default();
                second.push_str(&body);
                second.push_str(&format!("const {} = {{ {} }};\n", alias, names));
                at = end;
                continue;
            }
        }
        second.push(chars[at]);
        at += 1;
    }

    // Any remaining line-start `import` followed by whitespace is an error.
    let chars: Vec<char> = second.chars().collect();
    let mut at = 0usize;
    while at < chars.len() {
        if (at == 0 || chars[at - 1] == '\n')
            && starts_with_chars(&chars, at, "import")
            && at + 6 < chars.len()
            && chars[at + 6].is_whitespace()
        {
            fail("glue still has an import after inlining snippets");
        }
        at += 1;
    }
    second
}

fn find_glue_name(page: &str) -> Option<String> {
    let chars: Vec<char> = page.chars().collect();
    let len = chars.len();
    let mut at = 0usize;
    while at < len {
        if starts_with_chars(&chars, at, "from") {
            let mut j = skip_ws_chars(&chars, at + 4);
            if j < len && (chars[j] == '\'' || chars[j] == '"') {
                j += 1;
                if starts_with_chars(&chars, j, "./") {
                    j += 2;
                    let start = j;
                    while j < len && chars[j] != '\'' && chars[j] != '"' {
                        j += 1;
                    }
                    if j < len {
                        let path: String = chars[start..j].iter().collect();
                        if path.starts_with("torch-client") && path.ends_with(".js") {
                            return Some(path);
                        }
                    }
                }
            }
        }
        at += 1;
    }
    None
}

fn find_global_assignment(
    page: &str,
    global_name: &str,
    capture_prefix: &str,
    suffix: &str,
) -> Option<String> {
    let chars: Vec<char> = page.chars().collect();
    let len = chars.len();
    let needle = format!("globalThis.{}", global_name);
    let needle_chars: Vec<char> = needle.chars().collect();
    let mut at = 0usize;
    while at + needle_chars.len() <= len {
        if chars[at..at + needle_chars.len()] == needle_chars[..] {
            let mut j = skip_ws_chars(&chars, at + needle_chars.len());
            if j < len && chars[j] == '=' {
                j = skip_ws_chars(&chars, j + 1);
                if j < len && (chars[j] == '\'' || chars[j] == '"') {
                    j += 1;
                    if starts_with_chars(&chars, j, "./") {
                        j += 2;
                        let start = j;
                        while j < len && chars[j] != '\'' && chars[j] != '"' {
                            j += 1;
                        }
                        if j < len {
                            let path: String = chars[start..j].iter().collect();
                            if path.starts_with(capture_prefix) && path.ends_with(suffix) {
                                return Some(path);
                            }
                        }
                    }
                }
            }
        }
        at += 1;
    }
    None
}

fn find_imp(page: &str, glue_name: &str) -> Option<(usize, usize, String)> {
    let bytes = page.as_bytes();
    let mut search = 0usize;
    while let Some(rel) = page[search..].find("import") {
        let start = search + rel;
        let mut j = start + 6;
        let after_import = skip_ws_str(page, j);
        if after_import == j {
            search = start + 1;
            continue;
        }
        j = after_import;
        if !page[j..].starts_with("init") {
            search = start + 1;
            continue;
        }
        j += 4;
        j = skip_ws_str(page, j);
        if j >= bytes.len() || bytes[j] != b',' {
            search = start + 1;
            continue;
        }
        j += 1;
        j = skip_ws_str(page, j);
        if j >= bytes.len() || bytes[j] != b'{' {
            search = start + 1;
            continue;
        }
        j += 1;
        let names_start = j;
        let names_end = match page[j..].find('}') {
            Some(offset) => j + offset,
            None => {
                search = start + 1;
                continue;
            }
        };
        j = names_end + 1;
        j = skip_ws_str(page, j);
        if !page[j..].starts_with("from") {
            search = start + 1;
            continue;
        }
        j += 4;
        j = skip_ws_str(page, j);
        if j >= bytes.len() || (bytes[j] != b'\'' && bytes[j] != b'"') {
            search = start + 1;
            continue;
        }
        j += 1;
        if !page[j..].starts_with("./") {
            search = start + 1;
            continue;
        }
        j += 2;
        if !page[j..].starts_with(glue_name) {
            search = start + 1;
            continue;
        }
        j += glue_name.len();
        if j >= bytes.len() || (bytes[j] != b'\'' && bytes[j] != b'"') {
            search = start + 1;
            continue;
        }
        j += 1;
        j = skip_ws_str(page, j);
        if j < bytes.len() && bytes[j] == b';' {
            j += 1;
        }
        return Some((start, j, page[names_start..names_end].to_string()));
    }
    None
}

fn skip_ws_str(text: &str, mut at: usize) -> usize {
    while at < text.len() {
        match text[at..].chars().next() {
            Some(ch) if ch.is_whitespace() => at += ch.len_utf8(),
            _ => break,
        }
    }
    at
}

fn base64_encode(data: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity((data.len() + 2) / 3 * 4);
    for chunk in data.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = if chunk.len() > 1 { chunk[1] as u32 } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] as u32 } else { 0 };
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((triple >> 18) & 0x3f) as usize] as char);
        out.push(TABLE[((triple >> 12) & 0x3f) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((triple >> 6) & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(triple & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

fn newest_site(root: &Path) -> PathBuf {
    let web_output = root.join("web-output");
    let mut best: Option<(SystemTime, PathBuf)> = None;
    if let Ok(entries) = fs::read_dir(&web_output) {
        for entry in entries.flatten() {
            let candidate = entry.path().join("site").join("index.html");
            if candidate.is_file() {
                let modified = fs::metadata(&candidate)
                    .and_then(|meta| meta.modified())
                    .unwrap_or(UNIX_EPOCH);
                let take = match &best {
                    None => true,
                    Some((time, _)) => modified > *time,
                };
                if take {
                    best = Some((modified, candidate));
                }
            }
        }
    }
    match best {
        Some((_, path)) => path.parent().unwrap_or(&web_output).to_path_buf(),
        None => fail("no web-output/*/site/index.html; run tools/build_web.sh first"),
    }
}

fn absolute_path(path: &Path) -> PathBuf {
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        env::current_dir()
            .map(|dir| dir.join(path))
            .unwrap_or_else(|_| path.to_path_buf())
    }
}

fn default_out(root: &Path, site: &Path) -> PathBuf {
    let abs = absolute_path(site);
    let build = abs.parent().unwrap_or_else(|| Path::new("."));
    let release = build.join("release-name.txt");
    match fs::read_to_string(&release) {
        Ok(name) => {
            let name = name.trim().to_string();
            let dist = root.join("dist");
            if let Err(err) = fs::create_dir_all(&dist) {
                fail(&format!("{}: {}", dist.display(), err));
            }
            dist.join(name)
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            build.join("torch-client-single.html")
        }
        Err(err) => fail(&format!("{}: {}", release.display(), err)),
    }
}

fn main() {
    let root = repo_root();
    let tools = root.join("tools");
    let argv: Vec<String> = env::args().collect();
    let site = if argv.len() > 1 {
        PathBuf::from(&argv[1])
    } else {
        newest_site(&root)
    };
    let out = if argv.len() > 2 {
        PathBuf::from(&argv[2])
    } else {
        default_out(&root, &site)
    };
    println!("packing {}", site.display());

    let page = read_text(&site.join("index.html"));
    let glue_name = find_glue_name(&page)
        .unwrap_or_else(|| fail("page has no static import of the glue"));
    let glue = read_text(&site.join(&glue_name));
    let glue = inline_glue(&glue, &site);

    let worker_name = find_global_assignment(&page, "torchWorker", "worker", ".js")
        .unwrap_or_else(|| fail("page has no torchWorker line"));
    let worker_path = site.join(&worker_name);
    let worker_src = if worker_path.exists() {
        Some(read_text(&worker_path))
    } else {
        None
    };

    let seed_worker = find_global_assignment(&page, "torchSeedWorker", "seed_worker", ".js");
    let seed_wasm_ref = find_global_assignment(&page, "torchSeedWasm", "seedcrack_wasm", ".wasm");
    let mut seed_worker_name: Option<String> = None;
    let mut seed_wasm_name: Option<String> = None;
    let mut seed_worker_src: Option<String> = None;
    let mut seed_wasm: Option<String> = None;
    if let (Some(sw), Some(sm)) = (seed_worker, seed_wasm_ref) {
        let sw_path = site.join(&sw);
        let sm_path = site.join(&sm);
        if sw_path.exists() && sm_path.exists() {
            seed_worker_name = Some(sw.clone());
            seed_wasm_name = Some(sm.clone());
            seed_worker_src = Some(read_text(&sw_path));
            let raw = fs::read(&sm_path)
                .unwrap_or_else(|err| fail(&format!("{}: {}", sm_path.display(), err)));
            let encoded = base64_encode(&raw);
            seed_wasm = Some(encoded.clone());
            println!(
                "seed worker {}, search module {} ({:.0} KB)",
                sw,
                sm,
                encoded.len() as f64 * 3.0 / 4.0 / 1e3
            );
        }
    }

    let world_worker_ref = find_global_assignment(&page, "torchWorldWorker", "world_worker", ".js");
    let world_wasm_ref =
        find_global_assignment(&page, "torchWorldWasm", "torch_world", ".wasm.gz");
    let mut world_name: Option<String> = None;
    let mut world_src: Option<String> = None;
    let mut world: Vec<u8> = Vec::new();
    if let (Some(ww), Some(wm)) = (world_worker_ref, world_wasm_ref) {
        let ww_path = site.join(&ww);
        let wm_path = site.join(&wm);
        if ww_path.exists() && wm_path.exists() {
            world_name = Some(ww.clone());
            let worker = read_text(&ww_path);
            let single = read_text(&tools.join("world_single.js"));
            world_src = Some(format!(
                "\"use strict\"; globalThis.SharedArrayBuffer ??= ArrayBuffer;\n{}\n{}",
                worker, single
            ));
            let compressed = gzip_decompress(&wm_path);
            let (patched, _, _) =
                world_wasm::patch(&compressed).unwrap_or_else(|err| fail(&err));
            world = patched;
        }
    }

    let mut page = page;
    let (imp_start, imp_end, names_raw) = find_imp(&page, &glue_name)
        .unwrap_or_else(|| fail("could not find the page's `import init, {...}` line"));
    let names = names_raw.trim().to_string();
    let replacement = format!(
        "await window.__ready;\nconst {{ default: init, {} }} = await import(window.__glueUrl);",
        names
    );
    page.replace_range(imp_start..imp_end, &replacement);
    page = page.replace(
        &format!("import(\"./{}\")", glue_name),
        "import(window.__glueUrl)",
    );
    if page.contains(&format!("./{}", glue_name)) {
        fail(&format!("page still names ./{}", glue_name));
    }
    if !page.contains("<meta charset=\"utf-8\">") {
        fail("page has no <meta charset=\"utf-8\"> to replace");
    }
    page = page.replacen(
        "<meta charset=\"utf-8\">",
        "<meta charset=\"windows-1252\">",
        1,
    );

    let wasm_path = {
        let mut wasm_paths: Vec<PathBuf> = Vec::new();
        match fs::read_dir(&site) {
            Ok(entries) => {
                for entry in entries.flatten() {
                    let name = entry.file_name();
                    let name = name.to_string_lossy();
                    if name.starts_with("torch-client_bg") && name.ends_with(".wasm.gz") {
                        wasm_paths.push(entry.path());
                    }
                }
            }
            Err(err) => fail(&format!("{}: {}", site.display(), err)),
        }
        wasm_paths.sort();
        match wasm_paths.pop() {
            Some(path) => path,
            None => fail(&format!("no torch-client_bg*.wasm.gz in {}", site.display())),
        }
    };
    let wasm_name = wasm_path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| fail("wasm path has no file name"));
    let wasm = gzip_decompress(&wasm_path);
    let packed = compress(&glue, &wasm, &world);
    let (body, esc, table) = escape(&packed);
    println!(
        "wasm {:.1} MB, world {:.1} MB, lzma {:.1} MB, escaped {:.1} MB",
        wasm.len() as f64 / 1e6,
        world.len() as f64 / 1e6,
        packed.len() as f64 / 1e6,
        body.len() as f64 / 1e6
    );

    let decoder = read_text(&tools.join("lzma_dec.js"));
    let world_page = if world_src.is_some() {
        read_text(&tools.join("world_page.js"))
    } else {
        String::new()
    };
    let mut boot = BOOT.to_string();
    boot = boot.replace("%(size)d", &packed.len().to_string());
    boot = boot.replace("%(high)s", &json_string(CP1252_HIGH));
    boot = boot.replace("%(table)s", &json_int_list(&table));
    boot = boot.replace("%(esc)d", &esc.to_string());
    boot = boot.replace("%(decoder)s", &json_string(&decoder));
    boot = boot.replace("%(wasm_name)s", &json_string(&wasm_name));
    boot = boot.replace("%(worker)s", &js_string_opt(&worker_src));
    boot = boot.replace("%(worker_ref)s", &json_string(&format!("./{}", worker_name)));
    boot = boot.replace("%(glue_ref)s", &json_string(&format!("./{}", glue_name)));
    boot = boot.replace("%(seed_worker)s", &js_string_opt(&seed_worker_src));
    boot = boot.replace(
        "%(seed_worker_ref)s",
        &json_string(&format!("./{}", seed_worker_name.unwrap_or_default())),
    );
    boot = boot.replace("%(seed_wasm)s", &js_string_opt(&seed_wasm));
    boot = boot.replace(
        "%(seed_wasm_name)s",
        &json_string(&seed_wasm_name.unwrap_or_default()),
    );
    boot = boot.replace("%(world_page)s", &world_page);
    boot = boot.replace("%(world_worker)s", &js_string_opt(&world_src));
    boot = boot.replace(
        "%(world_worker_ref)s",
        &json_string(&format!("./{}", world_name.unwrap_or_default())),
    );

    // Python's %-format turns `%%` in the template into a literal `%`; the
    // template embedded above already has those converted, and inserted JS
    // values are not scanned for format markers.
    let marker = "<script type=\"module\">";
    if !page.contains(marker) {
        fail("page has no module script");
    }
    let data_marker = "\0DATA\0";
    let packed_script = format!(
        "<script type=\"x\" id=\"packed\">{}</script>\n{}{}",
        data_marker, boot, marker
    );
    page = page.replacen(marker, &packed_script, 1);
    let ascii = ascii_page(&page);
    let pieces: Vec<&str> = ascii.split(data_marker).collect();
    if pieces.len() != 2 {
        fail("page did not leave exactly one data marker");
    }
    let mut output_bytes = Vec::with_capacity(pieces[0].len() + body.len() + pieces[1].len());
    output_bytes.extend_from_slice(pieces[0].as_bytes());
    output_bytes.extend_from_slice(&body);
    output_bytes.extend_from_slice(pieces[1].as_bytes());
    let mut file = fs::File::create(&out)
        .unwrap_or_else(|err| fail(&format!("{}: {}", out.display(), err)));
    file.write_all(&output_bytes)
        .unwrap_or_else(|err| fail(&format!("{}: {}", out.display(), err)));
    let size = fs::metadata(&out).map(|meta| meta.len()).unwrap_or(0);
    println!("wrote {} ({:.1} MB)", out.display(), size as f64 / 1e6);
}