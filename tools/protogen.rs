//! Rust port of `tools/protogen.py`.
//!
//! Generates the per-version protocol tables in `src/protocol/data/`:
//!   protogen packets [--source PATH] [--version NAME] [--output PATH]
//!   protogen remap --from NAME --to NAME [--output PATH]
//!   protogen metadata --from NAME --to NAME [--output PATH]

use std::collections::{BTreeSet, HashMap};
use std::env;
use std::fs;
use std::io::Write;
use std::path::{Component, Path, PathBuf};

// ---------------------------------------------------------------------------
// Ordered map

#[derive(Clone, Debug)]
struct OrderedMap<V> {
    entries: Vec<(String, V)>,
}

impl<V> OrderedMap<V> {
    fn new() -> Self {
        Self { entries: Vec::new() }
    }
    fn contains_key(&self, key: &str) -> bool {
        self.entries.iter().any(|(k, _)| k == key)
    }
    fn get(&self, key: &str) -> Option<&V> {
        self.entries.iter().find(|(k, _)| k == key).map(|(_, v)| v)
    }
    fn insert(&mut self, key: String, value: V) {
        if let Some((_, v)) = self.entries.iter_mut().find(|(k, _)| *k == key) {
            *v = value;
        } else {
            self.entries.push((key, value));
        }
    }
    fn setdefault(&mut self, key: String, value: V) -> &mut V {
        if let Some(idx) = self.entries.iter().position(|(k, _)| *k == key) {
            return &mut self.entries[idx].1;
        }
        self.entries.push((key, value));
        &mut self.entries.last_mut().unwrap().1
    }
    fn remove(&mut self, key: &str) -> Option<V> {
        if let Some(idx) = self.entries.iter().position(|(k, _)| k == key) {
            Some(self.entries.remove(idx).1)
        } else {
            None
        }
    }
    fn len(&self) -> usize {
        self.entries.len()
    }
    fn items(&self) -> &[(String, V)] {
        &self.entries
    }
}

// ---------------------------------------------------------------------------
// Minimal ordered JSON value + parser (matching Python json enough)

#[derive(Clone, Debug)]
enum Val {
    Null,
    Bool(bool),
    Num(String),
    Str(String),
    Arr(Vec<Val>),
    Obj(Vec<(String, Val)>),
}

struct JsonParser<'a> {
    text: &'a str,
    bytes: &'a [u8],
    i: usize,
}

impl<'a> JsonParser<'a> {
    fn new(text: &'a str) -> Self {
        Self { text, bytes: text.as_bytes(), i: 0 }
    }
    fn err(&self, msg: &str) -> String {
        format!("{msg} at byte {}", self.i)
    }
    fn skip_ws(&mut self) {
        while self.i < self.bytes.len() && matches!(self.bytes[self.i], b' ' | b'\t' | b'\n' | b'\r') {
            self.i += 1;
        }
    }
    fn parse(mut self) -> Result<Val, String> {
        self.skip_ws();
        let v = self.value()?;
        self.skip_ws();
        if self.i != self.bytes.len() {
            return Err(self.err("Extra data"));
        }
        Ok(v)
    }
    fn value(&mut self) -> Result<Val, String> {
        self.skip_ws();
        if self.i >= self.bytes.len() {
            return Err(self.err("Expecting value"));
        }
        match self.bytes[self.i] {
            b'"' => self.string().map(Val::Str),
            b'{' => self.object(),
            b'[' => self.array(),
            b't' => self.literal("true", Val::Bool(true)),
            b'f' => self.literal("false", Val::Bool(false)),
            b'n' => self.literal("null", Val::Null),
            b'-' | b'0'..=b'9' => self.number(),
            _ => Err(self.err("Expecting value")),
        }
    }
    fn literal(&mut self, word: &str, val: Val) -> Result<Val, String> {
        if self.text[self.i..].starts_with(word) {
            self.i += word.len();
            Ok(val)
        } else {
            Err(self.err("Expecting value"))
        }
    }
    fn number(&mut self) -> Result<Val, String> {
        let start = self.i;
        if self.bytes[self.i] == b'-' {
            self.i += 1;
        }
        if self.i >= self.bytes.len() || !self.bytes[self.i].is_ascii_digit() {
            return Err(self.err("Expecting value"));
        }
        while self.i < self.bytes.len() && self.bytes[self.i].is_ascii_digit() {
            self.i += 1;
        }
        if self.i < self.bytes.len() && self.bytes[self.i] == b'.' {
            self.i += 1;
            if self.i >= self.bytes.len() || !self.bytes[self.i].is_ascii_digit() {
                return Err(self.err("Expecting value"));
            }
            while self.i < self.bytes.len() && self.bytes[self.i].is_ascii_digit() {
                self.i += 1;
            }
        }
        if self.i < self.bytes.len() && matches!(self.bytes[self.i], b'e' | b'E') {
            self.i += 1;
            if self.i < self.bytes.len() && matches!(self.bytes[self.i], b'+' | b'-') {
                self.i += 1;
            }
            if self.i >= self.bytes.len() || !self.bytes[self.i].is_ascii_digit() {
                return Err(self.err("Expecting value"));
            }
            while self.i < self.bytes.len() && self.bytes[self.i].is_ascii_digit() {
                self.i += 1;
            }
        }
        Ok(Val::Num(self.text[start..self.i].to_string()))
    }
    fn hex4(&mut self) -> Result<u32, String> {
        if self.i + 4 > self.bytes.len() {
            return Err(self.err("Invalid \\uXXXX escape"));
        }
        let s = &self.text[self.i..self.i + 4];
        let v = u32::from_str_radix(s, 16).map_err(|_| self.err("Invalid \\uXXXX escape"))?;
        self.i += 4;
        Ok(v)
    }
    fn string(&mut self) -> Result<String, String> {
        self.i += 1;
        let mut out = String::new();
        while self.i < self.bytes.len() {
            let c = self.text[self.i..].chars().next().unwrap();
            if c == '"' {
                self.i += 1;
                return Ok(out);
            }
            if c == '\\' {
                self.i += 1;
                if self.i >= self.bytes.len() {
                    return Err(self.err("Unterminated string starting at"));
                }
                let e = self.text[self.i..].chars().next().unwrap();
                self.i += e.len_utf8();
                match e {
                    '"' => out.push('"'),
                    '\\' => out.push('\\'),
                    '/' => out.push('/'),
                    'b' => out.push('\u{8}'),
                    'f' => out.push('\u{c}'),
                    'n' => out.push('\n'),
                    'r' => out.push('\r'),
                    't' => out.push('\t'),
                    'u' => {
                        let v = self.hex4()?;
                        if (0xD800..=0xDBFF).contains(&v) {
                            if self.i + 2 <= self.bytes.len()
                                && self.bytes[self.i] == b'\\'
                                && self.bytes[self.i + 1] == b'u'
                            {
                                let save = self.i;
                                self.i += 2;
                                let lo = self.hex4()?;
                                if (0xDC00..=0xDFFF).contains(&lo) {
                                    let cp = 0x10000 + ((v - 0xD800) << 10) + (lo - 0xDC00);
                                    out.push(char::from_u32(cp).unwrap_or('\u{fffd}'));
                                } else {
                                    self.i = save;
                                    return Err(self.err("Unpaired surrogate"));
                                }
                            } else {
                                return Err(self.err("Unpaired surrogate"));
                            }
                        } else if (0xDC00..=0xDFFF).contains(&v) {
                            return Err(self.err("Unpaired surrogate"));
                        } else {
                            out.push(char::from_u32(v).unwrap_or('\u{fffd}'));
                        }
                    }
                    _ => return Err(self.err("Invalid \\escape")),
                }
                continue;
            }
            if (c as u32) < 0x20 {
                return Err(self.err("Invalid control character"));
            }
            out.push(c);
            self.i += c.len_utf8();
        }
        Err(self.err("Unterminated string starting at"))
    }
    fn object(&mut self) -> Result<Val, String> {
        self.i += 1;
        self.skip_ws();
        let mut entries: Vec<(String, Val)> = Vec::new();
        if self.i < self.bytes.len() && self.bytes[self.i] == b'}' {
            self.i += 1;
            return Ok(Val::Obj(entries));
        }
        loop {
            self.skip_ws();
            if self.i >= self.bytes.len() || self.bytes[self.i] != b'"' {
                return Err(self.err("Expecting property name enclosed in double quotes"));
            }
            let key = self.string()?;
            self.skip_ws();
            if self.i >= self.bytes.len() || self.bytes[self.i] != b':' {
                return Err(self.err("Expecting ':' delimiter"));
            }
            self.i += 1;
            let val = self.value()?;
            if let Some((_, v)) = entries.iter_mut().find(|(k, _)| *k == key) {
                *v = val;
            } else {
                entries.push((key, val));
            }
            self.skip_ws();
            if self.i >= self.bytes.len() {
                return Err(self.err("Expecting ',' delimiter"));
            }
            match self.bytes[self.i] {
                b',' => self.i += 1,
                b'}' => {
                    self.i += 1;
                    break;
                }
                _ => return Err(self.err("Expecting ',' delimiter")),
            }
        }
        Ok(Val::Obj(entries))
    }
    fn array(&mut self) -> Result<Val, String> {
        self.i += 1;
        self.skip_ws();
        let mut items = Vec::new();
        if self.i < self.bytes.len() && self.bytes[self.i] == b']' {
            self.i += 1;
            return Ok(Val::Arr(items));
        }
        loop {
            let val = self.value()?;
            items.push(val);
            self.skip_ws();
            if self.i >= self.bytes.len() {
                return Err(self.err("Expecting ',' delimiter"));
            }
            match self.bytes[self.i] {
                b',' => self.i += 1,
                b']' => {
                    self.i += 1;
                    break;
                }
                _ => return Err(self.err("Expecting ',' delimiter")),
            }
        }
        Ok(Val::Arr(items))
    }
}

fn parse_json(text: &str) -> Result<Val, String> {
    JsonParser::new(text).parse()
}

fn json_escape_ascii(s: &str, out: &mut String) {
    out.push('"');
    for c in s.chars() {
        let cp = c as u32;
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            _ if cp < 0x20 || cp == 0x7f => out.push_str(&format!("\\u{:04x}", cp)),
            _ if cp < 0x80 => out.push(c),
            _ if cp <= 0xffff => out.push_str(&format!("\\u{:04x}", cp)),
            _ => {
                let v = cp - 0x10000;
                let hi = 0xD800 + (v >> 10);
                let lo = 0xDC00 + (v & 0x3FF);
                out.push_str(&format!("\\u{:04x}\\u{:04x}", hi, lo));
            }
        }
    }
    out.push('"');
}

fn write_compact(v: &Val, out: &mut String) {
    match v {
        Val::Null => out.push_str("null"),
        Val::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Val::Num(n) => out.push_str(n),
        Val::Str(s) => json_escape_ascii(s, out),
        Val::Arr(items) => {
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                write_compact(item, out);
            }
            out.push(']');
        }
        Val::Obj(entries) => {
            out.push('{');
            for (i, (k, val)) in entries.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                json_escape_ascii(k, out);
                out.push_str(": ");
                write_compact(val, out);
            }
            out.push('}');
        }
    }
}

fn compact_string(v: &Val) -> String {
    let mut out = String::new();
    write_compact(v, &mut out);
    out
}

fn write_indent2(v: &Val, level: usize, out: &mut String) {
    match v {
        Val::Null | Val::Bool(_) | Val::Num(_) | Val::Str(_) => write_compact(v, out),
        Val::Arr(items) => {
            if items.is_empty() {
                out.push_str("[]");
                return;
            }
            out.push_str("[\n");
            let indent = "  ".repeat(level + 1);
            for (idx, item) in items.iter().enumerate() {
                out.push_str(&indent);
                write_indent2(item, level + 1, out);
                if idx + 1 < items.len() {
                    out.push(',');
                }
                out.push('\n');
            }
            out.push_str(&"  ".repeat(level));
            out.push(']');
        }
        Val::Obj(entries) => {
            if entries.is_empty() {
                out.push_str("{}");
                return;
            }
            out.push_str("{\n");
            let indent = "  ".repeat(level + 1);
            for (idx, (k, val)) in entries.iter().enumerate() {
                out.push_str(&indent);
                json_escape_ascii(k, out);
                out.push_str(": ");
                write_indent2(val, level + 1, out);
                if idx + 1 < entries.len() {
                    out.push(',');
                }
                out.push('\n');
            }
            out.push_str(&"  ".repeat(level));
            out.push('}');
        }
    }
}

fn indent2_string(v: &Val) -> String {
    let mut out = String::new();
    write_indent2(v, 0, &mut out);
    out
}

fn as_obj<'a>(v: &'a Val, what: &str) -> Result<&'a [(String, Val)], String> {
    match v {
        Val::Obj(entries) => Ok(entries),
        _ => Err(format!("expected JSON object for {what}")),
    }
}

fn obj_get<'a>(entries: &'a [(String, Val)], key: &str) -> Option<&'a Val> {
    entries.iter().find(|(k, _)| k == key).map(|(_, v)| v)
}

fn as_i64(v: &Val) -> Option<i64> {
    match v {
        Val::Num(n) => n.parse::<i64>().ok(),
        Val::Bool(b) => Some(if *b { 1 } else { 0 }),
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// Python repr helpers / small text helpers

fn is_py_space(c: char) -> bool {
    c.is_whitespace() || ('\u{1c}'..='\u{1f}').contains(&c)
}

fn py_repr(s: &str) -> String {
    let use_double = s.contains('\'') && !s.contains('"');
    let quote = if use_double { '"' } else { '\'' };
    let mut out = String::new();
    out.push(quote);
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c == quote => {
                out.push('\\');
                out.push(c);
            }
            c if (c as u32) < 0x20 || c as u32 == 0x7f => {
                out.push_str(&format!("\\x{:02x}", c as u32));
            }
            c => out.push(c),
        }
    }
    out.push(quote);
    out
}

fn py_repr_val(v: &Val) -> String {
    match v {
        Val::Null => "None".to_string(),
        Val::Bool(b) => if *b { "True" } else { "False" }.to_string(),
        Val::Num(n) => n.clone(),
        Val::Str(s) => py_repr(s),
        _ => compact_string(v),
    }
}

fn py_list_runs(table: &[(i64, Option<i64>)]) -> String {
    let items: Vec<String> = table
        .iter()
        .map(|(id, offset)| match offset {
            Some(o) => format!("[{id}, {o}]"),
            None => format!("[{id}, None]"),
        })
        .collect();
    format!("[{}]", items.join(", "))
}

// ---------------------------------------------------------------------------
// FAIL / file helpers

fn read_file(path: &Path) -> Result<String, String> {
    if !path.is_file() {
        return Err(format!("missing {}", path.display()));
    }
    fs::read_to_string(path).map_err(|e| e.to_string())
}

fn ensure_parent(path: &Path) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

fn path_sort_key(path: &Path) -> Vec<String> {
    path.components()
        .map(|c| match c {
            Component::RootDir => "/".to_string(),
            Component::CurDir => ".".to_string(),
            Component::ParentDir => "..".to_string(),
            Component::Prefix(p) => p.as_os_str().to_string_lossy().to_string(),
            Component::Normal(s) => s.to_string_lossy().to_string(),
        })
        .collect()
}

fn sorted_paths(mut paths: Vec<PathBuf>) -> Vec<PathBuf> {
    paths.sort_by(|a, b| path_sort_key(a).cmp(&path_sort_key(b)));
    paths
}

fn collect_rglob(root: &Path, want_dir_named: bool, file_name_match: Option<&dyn Fn(&str) -> bool>) -> Vec<PathBuf> {
    fn walk(dir: &Path, want_dir_named: bool, file_name_match: Option<&dyn Fn(&str) -> bool>, out: &mut Vec<PathBuf>) {
        let entries = match fs::read_dir(dir) {
            Ok(e) => e,
            Err(_) => return,
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().to_string();
            let is_dir = path.is_dir();
            if let Some(matcher) = file_name_match {
                if !is_dir && matcher(&name) {
                    out.push(path.clone());
                }
            }
            if want_dir_named && is_dir && name == "entity" {
                out.push(path.clone());
            }
            if is_dir {
                walk(&path, want_dir_named, file_name_match, out);
            }
        }
    }
    let mut out = Vec::new();
    walk(root, want_dir_named, file_name_match, &mut out);
    sorted_paths(out)
}

// ---------------------------------------------------------------------------
// Python regex-ish scanners for Java sources

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

fn word_at(s: &str, p: usize) -> Option<(String, usize)> {
    let mut q = p;
    while q < s.len() {
        let c = s[q..].chars().next().unwrap();
        if is_word(c) {
            q += c.len_utf8();
        } else {
            break;
        }
    }
    if q == p {
        None
    } else {
        Some((s[p..q].to_string(), q))
    }
}

fn skip_py_ws(s: &str, p: usize) -> usize {
    let mut q = p;
    while q < s.len() {
        let c = s[q..].chars().next().unwrap();
        if is_py_space(c) {
            q += c.len_utf8();
        } else {
            break;
        }
    }
    q
}

fn starts_with_at(s: &str, p: usize, lit: &str) -> bool {
    s.get(p..).map(|r| r.starts_with(lit)).unwrap_or(false)
}

fn find_next(s: &str, start: usize, needle: &str) -> Option<usize> {
    s.get(start..)?.find(needle).map(|k| start + k)
}

// ---------------------------------------------------------------------------
// packets mode

const PHASES: [(&str, &str, &str); 5] = [
    ("handshake", "handshake", "HandshakeProtocols"),
    ("status", "status", "StatusProtocols"),
    ("login", "login", "LoginProtocols"),
    ("configuration", "configuration", "ConfigurationProtocols"),
    ("game", "game", "GameProtocols"),
];

fn decl_findall(src: &str) -> Vec<(String, String, String, String)> {
    // PacketType<\s*([A-Za-z0-9_.]+)\s*>\s+([A-Z0-9_]+)\s*=\s*create(Clientbound|Serverbound)\(\s*"([a-z0-9_/.]+)"\s*\)
    let mut out = Vec::new();
    let mut search = 0usize;
    let mut last_end = 0usize;
    while let Some(rel) = src[search..].find("PacketType<") {
        let start = search + rel;
        if start < last_end {
            search = start + 1;
            continue;
        }
        let mut p = start + "PacketType<".len();
        p = skip_py_ws(src, p);
        let class_start = p;
        while p < src.len() {
            let c = src[p..].chars().next().unwrap();
            if c.is_ascii_alphanumeric() || c == '_' || c == '.' {
                p += 1;
            } else {
                break;
            }
        }
        if p == class_start {
            search = start + 1;
            continue;
        }
        let packet_class = src[class_start..p].to_string();
        p = skip_py_ws(src, p);
        if !starts_with_at(src, p, ">") {
            search = start + 1;
            continue;
        }
        p += 1;
        let ws_start = p;
        p = skip_py_ws(src, p);
        if p == ws_start {
            search = start + 1;
            continue;
        }
        let const_start = p;
        while p < src.len() {
            let c = src[p..].chars().next().unwrap();
            if c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_' {
                p += 1;
            } else {
                break;
            }
        }
        if p == const_start {
            search = start + 1;
            continue;
        }
        let constant = src[const_start..p].to_string();
        p = skip_py_ws(src, p);
        if !starts_with_at(src, p, "=") {
            search = start + 1;
            continue;
        }
        p += 1;
        p = skip_py_ws(src, p);
        if !starts_with_at(src, p, "create") {
            search = start + 1;
            continue;
        }
        p += "create".len();
        let flow = if starts_with_at(src, p, "Clientbound") {
            p += "Clientbound".len();
            "Clientbound"
        } else if starts_with_at(src, p, "Serverbound") {
            p += "Serverbound".len();
            "Serverbound"
        } else {
            search = start + 1;
            continue;
        };
        if !starts_with_at(src, p, "(") {
            search = start + 1;
            continue;
        }
        p += 1;
        p = skip_py_ws(src, p);
        if !starts_with_at(src, p, "\"") {
            search = start + 1;
            continue;
        }
        p += 1;
        let res_start = p;
        while p < src.len() {
            let c = src[p..].chars().next().unwrap();
            if c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '/' || c == '.' {
                p += 1;
            } else {
                break;
            }
        }
        if p == res_start || !starts_with_at(src, p, "\"") {
            search = start + 1;
            continue;
        }
        let resource = src[res_start..p].to_string();
        p += 1;
        p = skip_py_ws(src, p);
        if !starts_with_at(src, p, ")") {
            search = start + 1;
            continue;
        }
        p += 1;
        out.push((packet_class, constant, flow.to_string(), resource));
        last_end = p;
        search = p;
    }
    out
}

fn packet_names(protocol_dir: &Path) -> Result<(OrderedMap<String>, HashMap<String, String>), String> {
    let mut files = Vec::new();
    let subdirs = match fs::read_dir(protocol_dir) {
        Ok(d) => d,
        Err(_) => return Err(format!("no *PacketTypes.java under {}", protocol_dir.display())),
    };
    for entry in subdirs.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if let Ok(inner) = fs::read_dir(&path) {
                for f in inner.flatten() {
                    let p = f.path();
                    let name = f.file_name().to_string_lossy().to_string();
                    if p.is_file() && name.ends_with("PacketTypes.java") {
                        files.push(p);
                    }
                }
            }
        }
    }
    files = sorted_paths(files);
    if files.is_empty() {
        return Err(format!("no *PacketTypes.java under {}", protocol_dir.display()));
    }
    let mut by_constant: OrderedMap<String> = OrderedMap::new();
    let mut by_class: HashMap<String, String> = HashMap::new();
    for path in files {
        let owner = path.file_stem().unwrap().to_string_lossy().to_string();
        let source = read_file(&path)?;
        for (packet_class, constant, _flow, resource) in decl_findall(&source) {
            let key = format!("{owner}.{constant}");
            if by_constant.contains_key(&key) {
                return Err(format!("{key} declared twice"));
            }
            by_constant.insert(key, resource.clone());
            by_class.entry(packet_class).or_insert(resource);
        }
    }
    Ok((by_constant, by_class))
}

fn split_args(text: &str, start: usize) -> Result<(Vec<String>, usize), String> {
    let mut depth = 0i32;
    let mut args = Vec::new();
    let mut current = start + 1;
    let mut i = current;
    while i < text.len() {
        let c = text[i..].chars().next().unwrap();
        if c == '(' || c == '[' || c == '{' {
            depth += 1;
        } else if c == ')' || c == ']' || c == '}' {
            if depth == 0 {
                args.push(text[current..i].trim_matches(is_py_space).to_string());
                return Ok((args, i + 1));
            }
            depth -= 1;
        } else if c == ',' && depth == 0 {
            args.push(text[current..i].trim_matches(is_py_space).to_string());
            current = i + 1;
        } else if c == '"' {
            match text[i + 1..].find('"') {
                Some(rel) => i = i + 1 + rel,
                None => return Err("unbalanced parentheses in a protocol builder chain".to_string()),
            }
        }
        i += c.len_utf8();
    }
    Err("unbalanced parentheses in a protocol builder chain".to_string())
}

fn template_bodies(source: &str) -> Result<Vec<(String, String)>, String> {
    let mut out = Vec::new();
    let mut search = 0usize;
    let needle = "ProtocolInfoBuilder.";
    while let Some(rel) = source[search..].find(needle) {
        let start = search + rel;
        let mut p = start + needle.len();
        let method_start = p;
        while p < source.len() {
            let c = source[p..].chars().next().unwrap();
            if c.is_ascii_alphabetic() {
                p += 1;
            } else {
                break;
            }
        }
        if p == method_start {
            search = start + 1;
            continue;
        }
        let method = source[method_start..p].to_string();
        if !starts_with_at(source, p, "(") {
            search = start + 1;
            continue;
        }
        p += 1;
        p = skip_py_ws(source, p);
        if !starts_with_at(source, p, "ConnectionProtocol.") {
            search = start + 1;
            continue;
        }
        p += "ConnectionProtocol.".len();
        let template_end = p;
        let start_delim = p - 1; // index of '.', matching Python match.end() - 1
        let (args, _end) = split_args(source, start_delim)?;
        let direction = if method.contains("erverbound") {
            "serverbound"
        } else if method.contains("lientbound") {
            "clientbound"
        } else {
            return Err(format!("cannot tell the direction of ProtocolInfoBuilder.{method}"));
        };
        if args.len() != 2 {
            return Err(format!("ProtocolInfoBuilder.{method} took {} arguments, expected 2", args.len()));
        }
        out.push((direction.to_string(), args[1].clone()));
        search = template_end;
    }
    Ok(out)
}

fn parse_delimiter(inner: &str) -> Option<String> {
    let mut p = 0usize;
    if !starts_with_at(inner, p, "new") {
        return None;
    }
    p += 3;
    let ws = p;
    p = skip_py_ws(inner, p);
    if p == ws {
        return None;
    }
    let start = p;
    while p < inner.len() {
        let c = inner[p..].chars().next().unwrap();
        if c.is_ascii_alphanumeric() || c == '_' {
            p += 1;
        } else {
            break;
        }
    }
    if p == start {
        return None;
    }
    let name = inner[start..p].to_string();
    if !starts_with_at(inner, p, "(") {
        return None;
    }
    p += 1;
    p = skip_py_ws(inner, p);
    if !starts_with_at(inner, p, ")") {
        return None;
    }
    p += 1;
    if p != inner.len() {
        return None;
    }
    Some(name)
}

fn scan_packets(
    body: &str,
    by_constant: &OrderedMap<String>,
    by_class: &HashMap<String, String>,
    where_: &str,
) -> Result<Vec<String>, String> {
    let mut names = Vec::new();
    let mut search = 0usize;
    loop {
        let a = find_next(body, search, ".addPacket(");
        let b = find_next(body, search, ".withBundlePacket(");
        let (pos, call, open_idx) = match (a, b) {
            (None, None) => break,
            (Some(x), None) => (x, "addPacket", x + ".addPacket".len()),
            (None, Some(y)) => (y, "withBundlePacket", y + ".withBundlePacket".len()),
            (Some(x), Some(y)) => {
                if x <= y {
                    (x, "addPacket", x + ".addPacket".len())
                } else {
                    (y, "withBundlePacket", y + ".withBundlePacket".len())
                }
            }
        };
        let _ = pos;
        let (args, _end) = split_args(body, open_idx)?;
        if call == "addPacket" {
            if args.len() != 2 && args.len() != 3 {
                return Err(format!("{where_}: addPacket took {} arguments", args.len()));
            }
            let key = &args[0];
            let resource = by_constant
                .get(key)
                .ok_or_else(|| format!("{where_}: unknown packet type {key}"))?;
            names.push(resource.clone());
        } else {
            if args.len() != 3 {
                return Err(format!("{where_}: withBundlePacket took {} arguments", args.len()));
            }
            let packet_class = parse_delimiter(&args[2])
                .ok_or_else(|| format!("{where_}: cannot read a delimiter out of {}", py_repr(&args[2])))?;
            let resource = by_class
                .get(&packet_class)
                .ok_or_else(|| format!("{where_}: no packet type declares {packet_class}"))?;
            names.push(resource.clone());
        }
        // Python finditer resumes after the matched `(`.
        search = open_idx + 1;
    }
    Ok(names)
}

fn generate_packets(source: &Path, version: &str, out: &Path) -> Result<(), String> {
    let meta_text = read_file(&source.join("version.json"))?;
    let meta = parse_json(&meta_text)?;
    let meta_entries = as_obj(&meta, "version.json")?;
    let protocol_val = obj_get(meta_entries, "protocol_version");
    let protocol = match protocol_val.and_then(as_i64) {
        Some(p) if matches!(protocol_val, Some(Val::Num(_))) => p,
        _ => return Err(format!("{}/version.json has no integer protocol_version", source.display())),
    };
    let id_val = obj_get(meta_entries, "id");
    let id_matches = matches!(id_val, Some(Val::Str(s)) if s == version);
    if !id_matches {
        let repr = id_val.map(py_repr_val).unwrap_or_else(|| "None".to_string());
        return Err(format!("{}/version.json is {}, asked for {}", source.display(), repr, py_repr(version)));
    }
    let protocol_dir = source.join("net/minecraft/network/protocol");
    let (by_constant, by_class) = packet_names(&protocol_dir)?;
    let mut table_entries: Vec<(String, Val)> = vec![
        ("version".to_string(), Val::Str(version.to_string())),
        ("protocol".to_string(), Val::Num(protocol.to_string())),
    ];
    let mut phase_data: Vec<(String, Vec<String>, Vec<String>)> = Vec::new();
    for (key, directory, stem) in PHASES {
        let text = read_file(&protocol_dir.join(directory).join(format!("{stem}.java")))?;
        let mut serverbound: Option<Vec<String>> = None;
        let mut clientbound: Option<Vec<String>> = None;
        for (direction, body) in template_bodies(&text)? {
            if direction == "serverbound" {
                if serverbound.is_some() {
                    return Err(format!("{stem}: two serverbound templates"));
                }
                serverbound = Some(scan_packets(&body, &by_constant, &by_class, &format!("{stem}/serverbound"))?);
            } else {
                if clientbound.is_some() {
                    return Err(format!("{stem}: two clientbound templates"));
                }
                clientbound = Some(scan_packets(&body, &by_constant, &by_class, &format!("{stem}/clientbound"))?);
            }
        }
        let sb = serverbound.unwrap_or_default();
        let cb = clientbound.unwrap_or_default();
        phase_data.push((key.to_string(), sb, cb));
    }
    for (key, sb, cb) in &phase_data {
        for (direction, names) in [("serverbound", sb), ("clientbound", cb)] {
            let unique: BTreeSet<&String> = names.iter().collect();
            if unique.len() != names.len() {
                return Err(format!("{key}/{direction} registers a packet twice"));
            }
        }
    }
    let game_entry = phase_data.iter().find(|(k, _, _)| k == "game").unwrap();
    if game_entry.2.is_empty() {
        return Err("no clientbound game packets".to_string());
    }
    if game_entry.2[0] != "bundle_delimiter" {
        return Err(format!(
            "game clientbound id 0 is {}, expected bundle_delimiter",
            game_entry.2[0]
        ));
    }
    for (key, sb, cb) in phase_data {
        table_entries.push((
            key,
            Val::Obj(vec![
                ("serverbound".to_string(), Val::Arr(sb.iter().map(|s| Val::Str(s.clone())).collect())),
                ("clientbound".to_string(), Val::Arr(cb.iter().map(|s| Val::Str(s.clone())).collect())),
            ]),
        ));
    }
    let table = Val::Obj(table_entries);
    ensure_parent(out)?;
    fs::write(out, format!("{}\n", indent2_string(&table))).map_err(|e| e.to_string())?;
    let total: usize = match &table {
        Val::Obj(entries) => entries
            .iter()
            .filter(|(k, _)| PHASES.iter().any(|(p, _, _)| p == k))
            .map(|(_, v)| match v {
                Val::Obj(phase) => phase
                    .iter()
                    .map(|(_, arr)| match arr {
                        Val::Arr(a) => a.len(),
                        _ => 0,
                    })
                    .sum::<usize>(),
                _ => 0,
            })
            .sum(),
        _ => 0,
    };
    println!(
        "protogen: {} (protocol {}), {} packets -> {}",
        version,
        protocol,
        total,
        out.display()
    );
    if let Val::Obj(entries) = &table {
        for (key, _, _) in PHASES {
            if let Some((_, phase)) = entries.iter().find(|(k, _)| k == key) {
                if let Val::Obj(items) = phase {
                    let sb = match obj_get(items, "serverbound") {
                        Some(Val::Arr(a)) => a.len(),
                        _ => 0,
                    };
                    let cb = match obj_get(items, "clientbound") {
                        Some(Val::Arr(a)) => a.len(),
                        _ => 0,
                    };
                    println!("  {:<14} {:>3} serverbound  {:>3} clientbound", key, sb, cb);
                }
            }
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// remap mode

const CLIENT_REGISTRIES: [&str; 14] = [
    "attribute",
    "block",
    "block_entity_type",
    "data_component_type",
    "entity_type",
    "game_event",
    "item",
    "menu",
    "mob_effect",
    "particle_type",
    "potion",
    "sound_event",
    "villager_profession",
    "villager_type",
];

const SERIALIZERS: &str = "net/minecraft/network/syncher/EntityDataSerializers.java";

fn reports(source: &Path, name: &str) -> Result<Val, String> {
    let path = source.join("generated").join("reports").join(format!("{name}.json"));
    if !path.is_file() {
        return Err(format!(
            "missing {}; run the server jar's data generator, see this script's header",
            path.display()
        ));
    }
    let text = read_file(&path)?;
    parse_json(&text)
}

fn registry_ids(source: &Path, registry: &str) -> Result<OrderedMap<i64>, String> {
    let key = format!("minecraft:{registry}");
    let data = reports(source, "registries")?;
    let root = as_obj(&data, "registries")?;
    let reg = obj_get(root, &key).ok_or_else(|| format!("{} has no {key} registry", source.display()))?;
    let reg_entries = as_obj(reg, "registry")?;
    let entries = obj_get(reg_entries, "entries").ok_or_else(|| format!("expected entries for {key}"))?;
    let entries = as_obj(entries, "entries")?;
    let mut out = OrderedMap::new();
    for (name, info) in entries {
        let info_entries = as_obj(info, "registry entry")?;
        let id = obj_get(info_entries, "protocol_id")
            .and_then(as_i64)
            .ok_or_else(|| format!("missing protocol_id for {name}"))?;
        out.insert(name.clone(), id);
    }
    Ok(out)
}

fn block_key(block: &str, props: &[(String, String)]) -> String {
    let mut s = format!("b{}:{}", block.len(), block);
    for (k, v) in props {
        s.push_str(&format!("|{}:{}={}:{}", k.len(), k, v.len(), v));
    }
    s
}

fn block_state_ids(source: &Path) -> Result<OrderedMap<i64>, String> {
    let data = reports(source, "blocks")?;
    let root = as_obj(&data, "blocks")?;
    let mut out = OrderedMap::new();
    for (block, info) in root {
        let info_entries = as_obj(info, "block entry")?;
        let states = match obj_get(info_entries, "states") {
            Some(Val::Arr(a)) => a,
            _ => continue,
        };
        for state in states {
            let state_entries = as_obj(state, "block state")?;
            let mut props: Vec<(String, String)> = Vec::new();
            if let Some(p) = obj_get(state_entries, "properties") {
                if let Val::Obj(p_entries) = p {
                    for (k, v) in p_entries {
                        let val = match v {
                            Val::Str(s) => s.clone(),
                            other => compact_string(other),
                        };
                        props.push((k.clone(), val));
                    }
                }
            }
            props.sort();
            let id = obj_get(state_entries, "id")
                .and_then(as_i64)
                .ok_or_else(|| format!("missing state id for {block}"))?;
            out.insert(block_key(block, &props), id);
        }
    }
    Ok(out)
}

fn register_serializer_findall(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let needle = "registerSerializer(";
    let mut search = 0usize;
    while let Some(rel) = text[search..].find(needle) {
        let start = search + rel;
        let p = start + needle.len();
        let mut q = p;
        while q < text.len() {
            let c = text[q..].chars().next().unwrap();
            if c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_' {
                q += 1;
            } else {
                break;
            }
        }
        if q > p && starts_with_at(text, q, ")") {
            out.push(text[p..q].to_string());
            search = q + 1;
        } else {
            search = start + 1;
        }
    }
    out
}

fn serializer_ids(source: &Path) -> Result<OrderedMap<i64>, String> {
    let path = source.join(SERIALIZERS);
    let text = read_file(&path)?;
    let names = register_serializer_findall(&text);
    if names.is_empty() {
        return Err(format!("no registerSerializer calls in {}", path.display()));
    }
    let mut out = OrderedMap::new();
    for (i, name) in names.into_iter().enumerate() {
        out.insert(name, i as i64);
    }
    Ok(out)
}

fn runs(source: &OrderedMap<i64>, target: &OrderedMap<i64>, what: &str) -> Result<Vec<(i64, Option<i64>)>, String> {
    let mut by_id: OrderedMap<String> = OrderedMap::new();
    for (name, id) in source.items() {
        let key = id.to_string();
        if by_id.contains_key(&key) {
            return Err(format!("{what}: id {id} is claimed by two entries"));
        }
        by_id.insert(key, name.clone());
    }
    let mut out = Vec::new();
    let mut previous: Option<Option<i64>> = None;
    let mut taken: HashMap<i64, i64> = HashMap::new();
    for id in 0..by_id.len() as i64 {
        let key = id.to_string();
        let name = by_id
            .get(&key)
            .ok_or_else(|| format!("{what}: the source version has a hole at id {id}"))?;
        let landing = target.get(name).copied();
        if let Some(landing) = landing {
            if let Some(prev_id) = taken.get(&landing) {
                return Err(format!(
                    "{what}: ids {prev_id} and {id} both land on {landing}"
                ));
            }
            taken.insert(landing, id);
        }
        let offset = landing.map(|l| l - id);
        if previous != Some(offset) {
            out.push((id, offset));
            previous = Some(offset);
        }
    }
    Ok(out)
}

fn renamed(registry: &str, old_ids: &OrderedMap<i64>, new_ids: &OrderedMap<i64>) -> OrderedMap<i64> {
    if registry == "data_component_type" {
        let (older, newer) = ("minecraft:swing_animation", "minecraft:attack_animation");
        if old_ids.contains_key(older)
            && !old_ids.contains_key(newer)
            && new_ids.contains_key(newer)
            && !new_ids.contains_key(older)
        {
            let mut copy = old_ids.clone();
            let val = copy.remove(older);
            if let Some(v) = val {
                copy.insert(newer.to_string(), v);
            }
            return copy;
        }
    }
    old_ids.clone()
}

#[derive(Clone)]
struct Meta {
    version: String,
    protocol: i64,
}

fn meta_val(meta: &Meta) -> Val {
    Val::Obj(vec![
        ("version".to_string(), Val::Str(meta.version.clone())),
        ("protocol".to_string(), Val::Num(meta.protocol.to_string())),
    ])
}

fn version_meta(source: &Path, version: &str) -> Result<Meta, String> {
    let text = read_file(&source.join("version.json"))?;
    let info = parse_json(&text)?;
    let entries = as_obj(&info, "version.json")?;
    let id_val = obj_get(entries, "id");
    let matches = matches!(id_val, Some(Val::Str(s)) if s == version);
    if !matches {
        let repr = id_val.map(py_repr_val).unwrap_or_else(|| "None".to_string());
        return Err(format!(
            "{}/version.json is {}, asked for {}",
            source.display(),
            repr,
            py_repr(version)
        ));
    }
    let protocol = obj_get(entries, "protocol_version")
        .and_then(as_i64)
        .ok_or_else(|| format!("{}/version.json has no protocol_version", source.display()))?;
    Ok(Meta { version: version.to_string(), protocol })
}

fn runs_val(runs: &[(i64, Option<i64>)]) -> Val {
    Val::Arr(
        runs.iter()
            .map(|(id, offset)| {
                Val::Arr(vec![
                    Val::Num(id.to_string()),
                    match offset {
                        Some(o) => Val::Num(o.to_string()),
                        None => Val::Null,
                    },
                ])
            })
            .collect(),
    )
}

fn generate_remap(
    old_source: &Path,
    old_version: &str,
    new_source: &Path,
    new_version: &str,
    out: &Path,
) -> Result<(), String> {
    let old_meta = version_meta(old_source, old_version)?;
    let new_meta = version_meta(new_source, new_version)?;
    if old_meta.protocol == new_meta.protocol {
        return Err("both versions speak the same protocol; there is nothing to remap".to_string());
    }
    let mut source_names: Vec<String> = CLIENT_REGISTRIES.iter().map(|s| s.to_string()).collect();
    source_names.push("block_state".to_string());
    source_names.push("entity_data_serializer".to_string());

    let mut forward_entries: Vec<(String, Val)> = Vec::new();
    let mut back_entries: Vec<(String, Val)> = Vec::new();
    let mut identity: Vec<String> = Vec::new();
    for name in &source_names {
        let (old_ids, new_ids_raw) = if CLIENT_REGISTRIES.contains(&name.as_str()) {
            (registry_ids(old_source, name)?, registry_ids(new_source, name)?)
        } else if name == "block_state" {
            (block_state_ids(old_source)?, block_state_ids(new_source)?)
        } else {
            (serializer_ids(old_source)?, serializer_ids(new_source)?)
        };
        let old_ids = if CLIENT_REGISTRIES.contains(&name.as_str()) {
            renamed(name, &old_ids, &new_ids_raw)
        } else {
            old_ids
        };
        let new_ids = new_ids_raw;
        let forward = runs(&old_ids, &new_ids, name)?;
        let back = runs(&new_ids, &old_ids, &format!("{name} (reversed)"))?;
        forward_entries.push((
            name.clone(),
            Val::Obj(vec![
                ("count".to_string(), Val::Num(old_ids.len().to_string())),
                ("runs".to_string(), runs_val(&forward)),
            ]),
        ));
        back_entries.push((
            name.clone(),
            Val::Obj(vec![
                ("count".to_string(), Val::Num(new_ids.len().to_string())),
                ("runs".to_string(), runs_val(&back)),
            ]),
        ));
        if forward == vec![(0, Some(0))] && old_ids.len() == new_ids.len() {
            identity.push(name.clone());
        }
    }
    let table = Val::Obj(vec![
        ("from".to_string(), meta_val(&old_meta)),
        ("to".to_string(), meta_val(&new_meta)),
        ("forward".to_string(), Val::Obj(forward_entries.clone())),
        ("back".to_string(), Val::Obj(back_entries.clone())),
    ]);
    ensure_parent(out)?;
    fs::write(out, format!("{}\n", indent2_string(&table))).map_err(|e| e.to_string())?;
    println!(
        "protogen: {} ({}) -> {} ({}) -> {}",
        old_meta.version,
        old_meta.protocol,
        new_meta.version,
        new_meta.protocol,
        out.display()
    );
    for (name, _) in source_names.iter().enumerate().map(|(i, n)| (n, i)) {
        let _ = name;
    }
    for name in &source_names {
        let fwd = forward_entries
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v)
            .unwrap();
        let back = back_entries
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v)
            .unwrap();
        let (count, fwd_runs_len) = match fwd {
            Val::Obj(es) => {
                let count = obj_get(es, "count").and_then(as_i64).unwrap_or(0);
                let runs_len = match obj_get(es, "runs") {
                    Some(Val::Arr(a)) => a.len(),
                    _ => 0,
                };
                (count, runs_len)
            }
            _ => (0, 0),
        };
        let holes = match back {
            Val::Obj(es) => match obj_get(es, "runs") {
                Some(Val::Arr(a)) => a
                    .iter()
                    .filter(|r| match r {
                        Val::Arr(v) => matches!(v.get(1), Some(Val::Null)),
                        _ => false,
                    })
                    .count(),
                _ => 0,
            },
            _ => 0,
        };
        let note = if identity.iter().any(|n| n == name) {
            "identity".to_string()
        } else {
            format!("{fwd_runs_len} runs")
        };
        let holes_note = if holes > 0 {
            format!(", {holes} back with no counterpart")
        } else {
            String::new()
        };
        println!("  {:<24} {:>6} ids  {}{}", name, count, note, holes_note);
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// metadata mode

const SERIALIZER_NAMES: [(&str, &str); 15] = [
    ("INTEGER", "INT"),
    ("TEXT_COMPONENT", "COMPONENT"),
    ("OPTIONAL_TEXT_COMPONENT", "OPTIONAL_COMPONENT"),
    ("ROTATION", "ROTATIONS"),
    ("FACING", "DIRECTION"),
    ("LAZY_ENTITY_REFERENCE", "OPTIONAL_LIVING_ENTITY_REFERENCE"),
    ("NBT_COMPONENT", "COMPOUND_TAG"),
    ("ENTITY_POSE", "POSE"),
    ("OPTIONAL_INT", "OPTIONAL_UNSIGNED_INT"),
    ("PARTICLE_LIST", "PARTICLES"),
    ("ARM", "HUMANOID_ARM"),
    ("PROFILE", "RESOLVABLE_PROFILE"),
    ("OXIDATION_LEVEL", "WEATHERING_COPPER_STATE"),
    ("QUATERNION_F", "QUATERNION"),
    ("VECTOR_3F", "VECTOR3"),
];

fn line_starts(text: &str) -> Vec<usize> {
    let mut out = vec![0];
    for (i, c) in text.char_indices() {
        if c == '\n' {
            out.push(i + 1);
        }
    }
    out
}

fn parse_package(text: &str) -> Option<String> {
    for pos in line_starts(text) {
        if starts_with_at(text, pos, "package") {
            let mut p = pos + "package".len();
            let ws = p;
            p = skip_py_ws(text, p);
            if p == ws {
                continue;
            }
            let start = p;
            while p < text.len() {
                let c = text[p..].chars().next().unwrap();
                if is_word(c) || c == '.' {
                    p += c.len_utf8();
                } else {
                    break;
                }
            }
            if p > start && starts_with_at(text, p, ";") {
                return Some(text[start..p].to_string());
            }
        }
    }
    None
}

fn parse_imports(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for pos in line_starts(text) {
        if starts_with_at(text, pos, "import") {
            let mut p = pos + "import".len();
            let ws = p;
            p = skip_py_ws(text, p);
            if p == ws {
                continue;
            }
            let start = p;
            while p < text.len() {
                let c = text[p..].chars().next().unwrap();
                if is_word(c) || c == '.' {
                    p += c.len_utf8();
                } else {
                    break;
                }
            }
            if p > start && starts_with_at(text, p, ";") {
                out.push(text[start..p].to_string());
            }
        }
    }
    out
}

fn parse_class_decls(text: &str) -> Vec<(String, Option<String>)> {
    let mut out = Vec::new();
    let mut last_end = 0usize;
    for pos in line_starts(text) {
        if pos < last_end {
            continue;
        }
        let mut p = skip_py_ws(text, pos);
        let mut matched_modifier = true;
        if starts_with_at(text, p, "public ") {
            p += "public ".len();
        } else if starts_with_at(text, p, "protected ") {
            p += "protected ".len();
        } else if starts_with_at(text, p, "private ") {
            p += "private ".len();
        } else {
            matched_modifier = false;
        }
        let _ = matched_modifier;
        if starts_with_at(text, p, "static ") {
            p += "static ".len();
        }
        loop {
            if starts_with_at(text, p, "abstract ") {
                p += "abstract ".len();
            } else if starts_with_at(text, p, "final ") {
                p += "final ".len();
            } else if starts_with_at(text, p, "sealed ") {
                p += "sealed ".len();
            } else if starts_with_at(text, p, "non-sealed ") {
                p += "non-sealed ".len();
            } else {
                break;
            }
        }
        let after_kw: usize;
        if starts_with_at(text, p, "class") {
            p += "class".len();
            after_kw = p;
        } else if starts_with_at(text, p, "record") {
            p += "record".len();
            after_kw = p;
        } else {
            continue;
        }
        let p_ws = skip_py_ws(text, p);
        if p_ws == after_kw {
            continue;
        }
        p = p_ws;
        let (name, mut q) = match word_at(text, p) {
            Some(v) => v,
            None => continue,
        };
        // (?:<[^{]*?>)?
        if starts_with_at(text, q, "<") {
            let mut r = q + 1;
            let mut found = None;
            while r < text.len() {
                let c = text[r..].chars().next().unwrap();
                if c == '{' {
                    break;
                }
                if c == '>' {
                    found = Some(r + 1);
                    break;
                }
                r += c.len_utf8();
            }
            if let Some(r2) = found {
                q = r2;
            }
        }
        // (?:\s+extends\s+([\w.]+))?
        let mut extends = None;
        let save = q;
        let ws1 = q;
        q = skip_py_ws(text, q);
        if q > ws1 && starts_with_at(text, q, "extends") {
            q += "extends".len();
            let ws2 = q;
            q = skip_py_ws(text, q);
            if q > ws2 {
                let start = q;
                while q < text.len() {
                    let c = text[q..].chars().next().unwrap();
                    if is_word(c) || c == '.' {
                        q += c.len_utf8();
                    } else {
                        break;
                    }
                }
                if q > start {
                    extends = Some(text[start..q].to_string());
                } else {
                    q = save;
                }
            } else {
                q = save;
            }
        } else {
            q = save;
        }
        out.push((name, extends));
        last_end = q;
    }
    out
}

fn parse_define_ids(text: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let prefixes = ["DataTracker.registerData(", "SynchedEntityData.defineId("];
    let mut search = 0usize;
    while search < text.len() {
        let (which, pos) = if let Some(x) = find_next(text, search, prefixes[0]) {
            (0usize, x)
        } else {
            (1usize, usize::MAX)
        };
        let y = find_next(text, search, prefixes[1]);
        let (prefix, start) = match y {
            Some(y) if y < pos => (prefixes[1], y),
            _ => (prefixes[which], pos),
        };
        if start == usize::MAX {
            break;
        }
        let mut p = start + prefix.len();
        let ws0 = p;
        p = skip_py_ws(text, p);
        let _ = ws0;
        let (owner, q) = match word_at(text, p) {
            Some(v) => v,
            None => {
                search = start + 1;
                continue;
            }
        };
        p = q;
        if !starts_with_at(text, p, ".class") {
            search = start + 1;
            continue;
        }
        p += ".class".len();
        p = skip_py_ws(text, p);
        if !starts_with_at(text, p, ",") {
            search = start + 1;
            continue;
        }
        p += 1;
        let ws1 = p;
        p = skip_py_ws(text, p);
        let _ = ws1;
        let ser_start = p;
        while p < text.len() {
            let c = text[p..].chars().next().unwrap();
            if is_word(c) || c == '.' {
                p += c.len_utf8();
            } else {
                break;
            }
        }
        if p == ser_start {
            search = start + 1;
            continue;
        }
        let serializer = text[ser_start..p].to_string();
        p = skip_py_ws(text, p);
        if !starts_with_at(text, p, ")") {
            search = start + 1;
            continue;
        }
        p += 1;
        out.push((owner, serializer));
        search = p;
    }
    out
}

fn parse_entity_type_decls(text: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let needle = "public static final EntityType<";
    let mut search = 0usize;
    while let Some(rel) = text[search..].find(needle) {
        let start = search + rel;
        let mut p = start + needle.len();
        let cls_start = p;
        while p < text.len() {
            let c = text[p..].chars().next().unwrap();
            if is_word(c) || c == '.' {
                p += c.len_utf8();
            } else {
                break;
            }
        }
        if p == cls_start || !starts_with_at(text, p, ">") {
            search = start + 1;
            continue;
        }
        let cls = text[cls_start..p].to_string();
        p += 1;
        let ws = p;
        p = skip_py_ws(text, p);
        if p == ws {
            search = start + 1;
            continue;
        }
        let (field, q) = match word_at(text, p) {
            Some(v) => v,
            None => {
                search = start + 1;
                continue;
            }
        };
        p = q;
        if !starts_with_at(text, p, ";") {
            search = start + 1;
            continue;
        }
        p += 1;
        out.push((cls, field));
        search = p;
    }
    out
}

#[derive(Clone)]
struct ClassInfo {
    package: String,
    imports: HashMap<String, String>,
    extends: Option<String>,
}

fn class_index(root: &Path) -> Result<(HashMap<String, Option<String>>, HashMap<String, Vec<String>>), String> {
    let files = collect_rglob(root, false, Some(&|name: &str| name.ends_with(".java")));
    let mut raw: OrderedMap<ClassInfo> = OrderedMap::new();
    let mut by_simple: HashMap<String, Vec<String>> = HashMap::new();
    let mut fields: HashMap<String, Vec<String>> = HashMap::new();
    for path in files {
        let source = read_file(&path)?;
        let package = parse_package(&source).unwrap_or_default();
        let mut imports = HashMap::new();
        for imp in parse_imports(&source) {
            if let Some((_, simple)) = imp.rsplit_once('.') {
                imports.insert(simple.to_string(), imp);
            }
        }
        let top = path.file_stem().unwrap().to_string_lossy().to_string();
        for (name, extends) in parse_class_decls(&source) {
            let full = format!(
                "{package}.{}",
                if name == top { name.clone() } else { format!("{top}${name}") }
            );
            raw.insert(full.clone(), ClassInfo { package: package.clone(), imports: imports.clone(), extends });
            by_simple.entry(name).or_default().push(full);
        }
        let mut found: OrderedMap<Vec<String>> = OrderedMap::new();
        for (owner, serializer) in parse_define_ids(&source) {
            let serializer = serializer.rsplit('.').next().unwrap_or(&serializer).to_string();
            let mapped = SERIALIZER_NAMES
                .iter()
                .find(|(k, _)| *k == serializer)
                .map(|(_, v)| v.to_string())
                .unwrap_or(serializer);
            if !found.contains_key(&owner) {
                found.insert(owner.clone(), Vec::new());
            }
            found.setdefault(owner, Vec::new()).push(mapped);
        }
        for (owner, serializers) in found.items() {
            let key = format!(
                "{package}.{}",
                if *owner == top { owner.clone() } else { format!("{top}${owner}") }
            );
            raw.setdefault(
                key.clone(),
                ClassInfo { package: package.clone(), imports: imports.clone(), extends: None },
            );
            fields.insert(key, serializers.clone());
        }
    }
    let raw_keys: BTreeSet<String> = raw.items().iter().map(|(k, _)| k.clone()).collect();
    let mut parents: HashMap<String, Option<String>> = HashMap::new();
    for (key, info) in raw.items() {
        let resolved = match &info.extends {
            None => None,
            Some(ext) => {
                let ext_simple = ext.rsplit('.').next().unwrap_or(ext);
                if let Some(imp) = info.imports.get(ext_simple) {
                    Some(imp.clone())
                } else {
                    let candidate = format!("{}.{}", info.package, ext_simple);
                    if raw_keys.contains(&candidate) {
                        Some(candidate)
                    } else {
                        let candidates = by_simple.get(ext_simple).cloned().unwrap_or_default();
                        let same: Vec<String> = candidates
                            .iter()
                            .filter(|c| c.starts_with(&format!("{}.", info.package)))
                            .cloned()
                            .collect();
                        if !same.is_empty() {
                            Some(same[0].clone())
                        } else if candidates.len() == 1 {
                            Some(candidates[0].clone())
                        } else {
                            None
                        }
                    }
                }
            }
        };
        parents.insert(key.clone(), resolved);
    }
    Ok((parents, fields))
}

type Chain = Vec<(String, Vec<String>)>;

fn entity_chains(root: &Path) -> Result<OrderedMap<Chain>, String> {
    let (parent, fields) = class_index(root)?;
    let entity_dirs = collect_rglob(root, true, None);
    let mut text = String::new();
    let mut package = String::new();
    for dir in entity_dirs {
        for name in ["EntityType.java", "EntityTypes.java"] {
            let path = dir.join(name);
            if path.is_file() {
                let body = read_file(&path)?;
                if let Some(pkg) = parse_package(&body) {
                    package = pkg;
                }
                text.push_str(&body);
            }
        }
    }
    if text.is_empty() {
        return Err(format!("no EntityType.java or EntityTypes.java under {}", root.display()));
    }
    let mut imports = HashMap::new();
    for imp in parse_imports(&text) {
        if let Some((_, simple)) = imp.rsplit_once('.') {
            imports.insert(simple.to_string(), imp);
        }
    }
    let mut out: OrderedMap<Chain> = OrderedMap::new();
    for (cls, field) in parse_entity_type_decls(&text) {
        let (outer, inner) = match cls.split_once('.') {
            Some((a, b)) => (a.to_string(), Some(b.to_string())),
            None => (cls.clone(), None),
        };
        let mut full = match imports.get(&outer) {
            Some(i) => i.clone(),
            None => format!("{package}.{outer}"),
        };
        if let Some(inner) = inner {
            full.push('$');
            full.push_str(&inner);
        }
        if !parent.contains_key(&full) {
            return Err(format!(
                "entity type {field}: class {full} not found under {}",
                root.display()
            ));
        }
        let mut chain: Chain = Vec::new();
        let mut cur = Some(full);
        while let Some(f) = cur {
            let label = f.rsplit('.').next().unwrap_or(&f).to_string();
            let flds = fields.get(&f).cloned().unwrap_or_default();
            chain.push((label, flds));
            cur = parent.get(&f).cloned().flatten();
        }
        chain.reverse();
        out.insert(field.to_lowercase(), chain);
    }
    Ok(out)
}

fn field_map(old: &Chain, new: &Chain) -> (Vec<Option<usize>>, bool) {
    if old.len() == new.len() {
        let mut out: Vec<Option<usize>> = Vec::new();
        let mut old_at = 0usize;
        let mut new_at = 0usize;
        for ((_, olds), (_, news)) in old.iter().zip(new.iter()) {
            for (k, serializer) in olds.iter().enumerate() {
                let same = k < news.len() && *serializer == news[k];
                let value = if same { Some(new_at + k) } else { None };
                if old_at + k >= out.len() {
                    out.resize(old_at + k + 1, None);
                }
                out[old_at + k] = value;
            }
            old_at += olds.len();
            new_at += news.len();
        }
        return (out, false);
    }
    let old_flat: Vec<String> = old.iter().flat_map(|(_, ss)| ss.iter().cloned()).collect();
    let new_flat: Vec<String> = new.iter().flat_map(|(_, ss)| ss.iter().cloned()).collect();
    let mut out: Vec<Option<usize>> = vec![None; old_flat.len()];
    let blocks = sequence_matcher_blocks(&old_flat, &new_flat);
    for (a, b, n) in blocks {
        for k in 0..n {
            if a + k < out.len() {
                out[a + k] = Some(b + k);
            }
        }
    }
    (out, true)
}

// Python difflib.SequenceMatcher(None, a, b, autojunk=False).get_matching_blocks()
fn find_longest_match(a: &[String], b: &[String], b2j: &HashMap<String, Vec<usize>>, alo: usize, ahi: usize, blo: usize, bhi: usize) -> (usize, usize, usize) {
    let mut besti = alo;
    let mut bestj = blo;
    let mut bestsize = 0usize;
    let mut j2len: HashMap<usize, usize> = HashMap::new();
    for i in alo..ahi {
        let mut newj2len: HashMap<usize, usize> = HashMap::new();
        if let Some(js) = b2j.get(&a[i]) {
            for &j in js {
                if j < blo {
                    continue;
                }
                if j >= bhi {
                    break;
                }
                let k = j2len.get(&(j.wrapping_sub(1))).copied().unwrap_or(0) + 1;
                newj2len.insert(j, k);
                if k > bestsize {
                    besti = i + 1 - k;
                    bestj = j + 1 - k;
                    bestsize = k;
                }
            }
        }
        j2len = newj2len;
    }
    while besti > alo && bestj > blo && a[besti - 1] == b[bestj - 1] {
        besti -= 1;
        bestj -= 1;
        bestsize += 1;
    }
    while besti + bestsize < ahi && bestj + bestsize < bhi && a[besti + bestsize] == b[bestj + bestsize] {
        bestsize += 1;
    }
    (besti, bestj, bestsize)
}

fn sequence_matcher_blocks(a: &[String], b: &[String]) -> Vec<(usize, usize, usize)> {
    let mut b2j: HashMap<String, Vec<usize>> = HashMap::new();
    for (j, elem) in b.iter().enumerate() {
        b2j.entry(elem.clone()).or_default().push(j);
    }
    let mut queue: Vec<(usize, usize, usize, usize)> = vec![(0, a.len(), 0, b.len())];
    let mut matching_blocks: Vec<(usize, usize, usize)> = Vec::new();
    while let Some((alo, ahi, blo, bhi)) = queue.pop() {
        let (i, j, k) = find_longest_match(a, b, &b2j, alo, ahi, blo, bhi);
        if k > 0 {
            matching_blocks.push((i, j, k));
            if alo < i && blo < j {
                queue.push((alo, i, blo, j));
            }
            if i + k < ahi && j + k < bhi {
                queue.push((i + k, ahi, j + k, bhi));
            }
        }
    }
    matching_blocks.sort();
    matching_blocks.push((a.len(), b.len(), 0));
    matching_blocks
}

fn generate_metadata(
    old_source: &Path,
    old_version: &str,
    new_source: &Path,
    new_version: &str,
    out: &Path,
) -> Result<(), String> {
    let old_meta = version_meta(old_source, old_version)?;
    let new_meta = version_meta(new_source, new_version)?;
    let old_chains = entity_chains(&old_source.join("net/minecraft"))?;
    let new_chains = entity_chains(&new_source.join("net/minecraft"))?;
    let mut names: Vec<String> = old_chains
        .items()
        .iter()
        .map(|(n, _)| n.clone())
        .filter(|n| new_chains.contains_key(n))
        .collect();
    names.sort();
    let mut types: Vec<(String, Vec<(i64, Option<i64>)>)> = Vec::new();
    for name in names {
        let old_chain = old_chains.get(&name).unwrap();
        let new_chain = new_chains.get(&name).unwrap();
        let (moved, guessed) = field_map(old_chain, new_chain);
        let mut old_map: OrderedMap<i64> = OrderedMap::new();
        let mut target_map: OrderedMap<i64> = OrderedMap::new();
        for (i, landing) in moved.iter().enumerate() {
            let key = i.to_string();
            old_map.insert(key.clone(), i as i64);
            if let Some(n) = landing {
                target_map.insert(key, *n as i64);
            }
        }
        let mut table = runs(&old_map, &target_map, &format!("metadata {name}"))?;
        if table.first() == Some(&(0, Some(0))) {
            table.remove(0);
        }
        if table.is_empty() {
            continue;
        }
        types.push((name.clone(), table.clone()));
        if guessed {
            eprintln!("{name}: aligned by serializer, check: {}", py_list_runs(&table));
        }
        if table.iter().any(|(_, offset)| offset.is_none()) {
            eprintln!("{name}: a field has no new index: {}", py_list_runs(&table));
        }
    }
    let mut lines: Vec<String> = Vec::new();
    for (name, table) in &types {
        let table_val = runs_val(table);
        lines.push(format!(
            "{}: {}",
            compact_string(&Val::Str(name.clone())),
            compact_string(&table_val)
        ));
    }
    let body = lines
        .iter()
        .map(|line| format!("  {line}"))
        .collect::<Vec<_>>()
        .join(",\n");
    let content = format!(
        "{{\n \"from\": {},\n \"to\": {},\n \"entity_types\": {{\n{}\n }}\n}}\n",
        compact_string(&meta_val(&old_meta)),
        compact_string(&meta_val(&new_meta)),
        body
    );
    ensure_parent(out)?;
    fs::write(out, content).map_err(|e| e.to_string())?;
    println!(
        "protogen: {} ({}) -> {} ({}), {} entity types -> {}",
        old_meta.version,
        old_meta.protocol,
        new_meta.version,
        new_meta.protocol,
        types.len(),
        out.display()
    );
    Ok(())
}

// ---------------------------------------------------------------------------
// main

struct Args {
    mode: String,
    version: Option<String>,
    source: Option<String>,
    old: Option<String>,
    new: Option<String>,
    old_source: Option<String>,
    new_source: Option<String>,
    output: Option<String>,
}

fn usage_error(msg: &str) -> ! {
    eprintln!("protogen: {msg}");
    std::process::exit(2);
}

fn parse_args() -> Args {
    let argv: Vec<String> = env::args().skip(1).collect();
    if argv.is_empty() {
        usage_error("the following arguments are required: mode");
    }
    let mut out = Args {
        mode: argv[0].clone(),
        version: None,
        source: None,
        old: None,
        new: None,
        old_source: None,
        new_source: None,
        output: None,
    };
    match out.mode.as_str() {
        "packets" | "remap" | "metadata" => {}
        other => usage_error(&format!("invalid choice: {other:?}")),
    }
    let mut i = 1usize;
    while i < argv.len() {
        let arg = &argv[i];
        let (name, val_opt) = if let Some((k, v)) = arg.split_once('=') {
            (k.to_string(), Some(v.to_string()))
        } else {
            (arg.clone(), None)
        };
        let need_val = |i: &mut usize, val_opt: Option<String>, argv: &Vec<String>, name: &str| -> String {
            if let Some(v) = val_opt {
                return v;
            }
            *i += 1;
            if *i >= argv.len() {
                usage_error(&format!("argument {name}: expected one argument"));
            }
            argv[*i].clone()
        };
        match name.as_str() {
            "-h" | "--help" => {
                println!("usage: protogen.py {{packets,remap,metadata}} ...");
                std::process::exit(0);
            }
            "--version" if out.mode == "packets" => {
                out.version = Some(need_val(&mut i, val_opt, &argv, "--version"));
            }
            "--source" if out.mode == "packets" => {
                out.source = Some(need_val(&mut i, val_opt, &argv, "--source"));
            }
            "--source-from" if out.mode == "remap" || out.mode == "metadata" => {
                out.old_source = Some(need_val(&mut i, val_opt, &argv, "--source-from"));
            }
            "--source-to" if out.mode == "remap" || out.mode == "metadata" => {
                out.new_source = Some(need_val(&mut i, val_opt, &argv, "--source-to"));
            }
            "--from" if out.mode == "remap" || out.mode == "metadata" => {
                out.old = Some(need_val(&mut i, val_opt, &argv, "--from"));
            }
            "--to" if out.mode == "remap" || out.mode == "metadata" => {
                out.new = Some(need_val(&mut i, val_opt, &argv, "--to"));
            }
            "--output" => {
                out.output = Some(need_val(&mut i, val_opt, &argv, "--output"));
            }
            _ => usage_error(&format!("unrecognized arguments: {arg}")),
        }
        i += 1;
    }
    out
}

fn run() -> Result<(), String> {
    let args = parse_args();
    let crate_root = env::var_os("TORCH_ROOT")
        .map(PathBuf::from)
        .unwrap_or_else(|| env::current_dir().unwrap_or_else(|_| PathBuf::from(".")));
    let tree = |version: &str| crate_root.join("reference").join(format!("minecraft-{version}"));
    let data = crate_root.join("src/protocol/data");
    match args.mode.as_str() {
        "packets" => {
            let version = args.version.unwrap_or_else(|| "26.3".to_string());
            let source = args.source.map(PathBuf::from).unwrap_or_else(|| tree(&version));
            let out = args
                .output
                .map(PathBuf::from)
                .unwrap_or_else(|| data.join(format!("packets-{version}.json")));
            generate_packets(&source, &version, &out)
        }
        "remap" | "metadata" => {
            let old = args.old.ok_or_else(|| "the following arguments are required: --from".to_string())?;
            let new = args.new.ok_or_else(|| "the following arguments are required: --to".to_string())?;
            let old_source = args
                .old_source
                .map(PathBuf::from)
                .unwrap_or_else(|| tree(&old));
            let new_source = args
                .new_source
                .map(PathBuf::from)
                .unwrap_or_else(|| tree(&new));
            let out = if let Some(output) = args.output {
                PathBuf::from(output)
            } else {
                let old_meta_val = parse_json(&read_file(&old_source.join("version.json"))?)?;
                let new_meta_val = parse_json(&read_file(&new_source.join("version.json"))?)?;
                let old_ok = as_obj(&old_meta_val, "version.json")?;
                let new_ok = as_obj(&new_meta_val, "version.json")?;
                let old_num = obj_get(old_ok, "protocol_version")
                    .and_then(as_i64)
                    .ok_or_else(|| "no protocol_version".to_string())?;
                let new_num = obj_get(new_ok, "protocol_version")
                    .and_then(as_i64)
                    .ok_or_else(|| "no protocol_version".to_string())?;
                data.join(format!("{}-{}-{}.json", args.mode, old_num, new_num))
            };
            if args.mode == "remap" {
                generate_remap(&old_source, &old, &new_source, &new, &out)
            } else {
                generate_metadata(&old_source, &old, &new_source, &new, &out)
            }
        }
        _ => unreachable!(),
    }
}

fn main() {
    if let Err(e) = run() {
        eprintln!("protogen: {e}");
        std::process::exit(1);
    }
    let _ = std::io::stdout().flush();
}