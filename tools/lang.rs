#!/usr/bin/env rust
//! Rust port of `tools/lang.py`: check and annotate the client's own strings.
//!
//!     tools/rs_tool.sh lang check
//!     tools/rs_tool.sh lang sync

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

const ENGLISH: &str = "en_us";
const RUSSIAN: &str = "ru_ru";
const PLURAL_FORMS: [&str; 3] = ["one", "few", "many"];
const GENERATED_AREAS: [&str; 2] = ["modules", "options"];
const HAND_WRITTEN: [&str; 2] = ["modules.category.", "modules.mode."];
const BUILTIN_FONT_AREA: &str = "install";

struct Report {
    errors: usize,
    warnings: usize,
}

impl Report {
    fn new() -> Self {
        Self { errors: 0, warnings: 0 }
    }

    fn error(&mut self, where_: &str, what: &str) {
        self.errors += 1;
        println!("error: {where_}: {what}");
    }

    fn warn(&mut self, where_: &str, what: &str) {
        self.warnings += 1;
        println!("warning: {where_}: {what}");
    }
}

// ---------------------------------------------------------------------------
// Minimal JSON parser/writer (std only), matching Python's json module enough
// for lang tables: ordered objects, duplicate detection, UTF-8 BOM handling,
// unpaired \u surrogates, indent=4 / ensure_ascii=False output.

#[derive(Clone, Debug)]
struct JStr {
    text: String,
    bad_surrogate: bool,
}

#[derive(Clone, Debug)]
enum Json {
    Null,
    Bool(bool),
    Num(String),
    Str(JStr),
    Arr(Vec<Json>),
    Obj(Vec<(JStr, Json)>),
}

struct JsonParser<'a> {
    text: &'a str,
    b: &'a [u8],
    i: usize,
    dups: Vec<String>,
}

impl<'a> JsonParser<'a> {
    fn new(text: &'a str) -> Self {
        Self { text, b: text.as_bytes(), i: 0, dups: Vec::new() }
    }

    fn line_col(&self, pos: usize) -> (usize, usize, usize) {
        let mut line = 1;
        let mut col = 1;
        let mut chars = 0;
        for (idx, c) in self.text.char_indices() {
            if idx >= pos {
                break;
            }
            chars += 1;
            if c == '\n' {
                line += 1;
                col = 1;
            } else {
                col += 1;
            }
        }
        (line, col, chars)
    }

    fn err(&self, msg: &str) -> String {
        let (line, col, ch) = self.line_col(self.i);
        format!("{msg}: line {line} column {col} (char {ch})")
    }

    fn skip_ws(&mut self) {
        while self.i < self.b.len() && matches!(self.b[self.i], b' ' | b'\t' | b'\n' | b'\r') {
            self.i += 1;
        }
    }

    fn parse(mut self) -> Result<(Json, Vec<String>), String> {
        self.skip_ws();
        let value = self.value()?;
        self.skip_ws();
        if self.i < self.b.len() {
            return Err(self.err("Extra data"));
        }
        Ok((value, self.dups))
    }

    fn value(&mut self) -> Result<Json, String> {
        self.skip_ws();
        if self.i >= self.b.len() {
            return Err(self.err("Expecting value"));
        }
        match self.b[self.i] {
            b'"' => self.string().map(Json::Str),
            b'{' => self.object(),
            b'[' => self.array(),
            b't' => self.literal("true", Json::Bool(true)),
            b'f' => self.literal("false", Json::Bool(false)),
            b'n' => self.literal("null", Json::Null),
            b'-' | b'0'..=b'9' => self.number(),
            _ => Err(self.err("Expecting value")),
        }
    }

    fn literal(&mut self, word: &str, val: Json) -> Result<Json, String> {
        if self.text[self.i..].starts_with(word) {
            self.i += word.len();
            Ok(val)
        } else {
            Err(self.err("Expecting value"))
        }
    }

    fn number(&mut self) -> Result<Json, String> {
        let start = self.i;
        if self.b[self.i] == b'-' {
            self.i += 1;
        }
        if self.i >= self.b.len() || !self.b[self.i].is_ascii_digit() {
            return Err(self.err("Expecting value"));
        }
        while self.i < self.b.len() && self.b[self.i].is_ascii_digit() {
            self.i += 1;
        }
        if self.i < self.b.len() && self.b[self.i] == b'.' {
            self.i += 1;
            if self.i >= self.b.len() || !self.b[self.i].is_ascii_digit() {
                return Err(self.err("Expecting value"));
            }
            while self.i < self.b.len() && self.b[self.i].is_ascii_digit() {
                self.i += 1;
            }
        }
        if self.i < self.b.len() && matches!(self.b[self.i], b'e' | b'E') {
            self.i += 1;
            if self.i < self.b.len() && matches!(self.b[self.i], b'+' | b'-') {
                self.i += 1;
            }
            if self.i >= self.b.len() || !self.b[self.i].is_ascii_digit() {
                return Err(self.err("Expecting value"));
            }
            while self.i < self.b.len() && self.b[self.i].is_ascii_digit() {
                self.i += 1;
            }
        }
        Ok(Json::Num(self.text[start..self.i].to_string()))
    }

    fn hex4(&mut self) -> Result<u32, String> {
        if self.i + 4 > self.b.len() {
            return Err(self.err("Invalid \\uXXXX escape"));
        }
        let s = &self.text[self.i..self.i + 4];
        let v = u32::from_str_radix(s, 16).map_err(|_| self.err("Invalid \\uXXXX escape"))?;
        self.i += 4;
        Ok(v)
    }

    fn string(&mut self) -> Result<JStr, String> {
        // assumes current byte is '"'
        self.i += 1;
        let mut out = String::new();
        let mut bad = false;
        while self.i < self.b.len() {
            let c = self.text[self.i..].chars().next().unwrap();
            if c == '"' {
                self.i += 1;
                return Ok(JStr { text: out, bad_surrogate: bad });
            }
            if c == '\\' {
                self.i += 1;
                if self.i >= self.b.len() {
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
                            if self.i + 2 <= self.b.len()
                                && self.b[self.i] == b'\\'
                                && self.b[self.i + 1] == b'u'
                            {
                                let save = self.i;
                                self.i += 2;
                                let lo = self.hex4()?;
                                if (0xDC00..=0xDFFF).contains(&lo) {
                                    let cp = 0x10000 + ((v - 0xD800) << 10) + (lo - 0xDC00);
                                    out.push(char::from_u32(cp).unwrap_or('\u{fffd}'));
                                } else {
                                    self.i = save;
                                    bad = true;
                                    out.push('\u{fffd}');
                                }
                            } else {
                                bad = true;
                                out.push('\u{fffd}');
                            }
                        } else if (0xDC00..=0xDFFF).contains(&v) {
                            bad = true;
                            out.push('\u{fffd}');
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

    fn object(&mut self) -> Result<Json, String> {
        self.i += 1; // {
        self.skip_ws();
        let mut entries: Vec<(JStr, Json)> = Vec::new();
        if self.i < self.b.len() && self.b[self.i] == b'}' {
            self.i += 1;
            return Ok(Json::Obj(entries));
        }
        loop {
            self.skip_ws();
            if self.i >= self.b.len() || self.b[self.i] != b'"' {
                return Err(self.err("Expecting property name enclosed in double quotes"));
            }
            let key = self.string()?;
            self.skip_ws();
            if self.i >= self.b.len() || self.b[self.i] != b':' {
                return Err(self.err("Expecting ':' delimiter"));
            }
            self.i += 1;
            let val = self.value()?;
            if let Some(pos) = entries.iter().position(|(k, _)| k.text == key.text) {
                self.dups.push(key.text.clone());
                entries[pos].1 = val;
            } else {
                entries.push((key, val));
            }
            self.skip_ws();
            if self.i >= self.b.len() {
                return Err(self.err("Expecting ',' delimiter"));
            }
            match self.b[self.i] {
                b',' => {
                    self.i += 1;
                }
                b'}' => {
                    self.i += 1;
                    break;
                }
                _ => return Err(self.err("Expecting ',' delimiter")),
            }
        }
        Ok(Json::Obj(entries))
    }

    fn array(&mut self) -> Result<Json, String> {
        self.i += 1; // [
        self.skip_ws();
        let mut items = Vec::new();
        if self.i < self.b.len() && self.b[self.i] == b']' {
            self.i += 1;
            return Ok(Json::Arr(items));
        }
        loop {
            let val = self.value()?;
            items.push(val);
            self.skip_ws();
            if self.i >= self.b.len() {
                return Err(self.err("Expecting ',' delimiter"));
            }
            match self.b[self.i] {
                b',' => {
                    self.i += 1;
                }
                b']' => {
                    self.i += 1;
                    break;
                }
                _ => return Err(self.err("Expecting ',' delimiter")),
            }
        }
        Ok(Json::Arr(items))
    }
}

fn strip_bom(s: &str) -> &str {
    s.strip_prefix('\u{feff}').unwrap_or(s)
}

fn parse_json(text: &str) -> Result<(Json, Vec<String>), String> {
    JsonParser::new(text).parse()
}

fn json_escape(s: &str, out: &mut String) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
}

fn write_json(v: &Json, level: usize, out: &mut String) {
    match v {
        Json::Null => out.push_str("null"),
        Json::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Json::Num(n) => out.push_str(n),
        Json::Str(s) => json_escape(&s.text, out),
        Json::Arr(items) => {
            if items.is_empty() {
                out.push_str("[]");
                return;
            }
            out.push_str("[\n");
            let indent = "    ".repeat(level + 1);
            for (idx, item) in items.iter().enumerate() {
                out.push_str(&indent);
                write_json(item, level + 1, out);
                if idx + 1 < items.len() {
                    out.push(',');
                }
                out.push('\n');
            }
            out.push_str(&"    ".repeat(level));
            out.push(']');
        }
        Json::Obj(entries) => {
            if entries.is_empty() {
                out.push_str("{}");
                return;
            }
            out.push_str("{\n");
            let indent = "    ".repeat(level + 1);
            for (idx, (k, val)) in entries.iter().enumerate() {
                out.push_str(&indent);
                json_escape(&k.text, out);
                out.push_str(": ");
                write_json(val, level + 1, out);
                if idx + 1 < entries.len() {
                    out.push(',');
                }
                out.push('\n');
            }
            out.push_str(&"    ".repeat(level));
            out.push('}');
        }
    }
}

fn render_table(entries: &[(String, Json)]) -> String {
    let obj = Json::Obj(entries.iter().map(|(k, v)| (JStr { text: k.clone(), bad_surrogate: false }, v.clone())).collect());
    let mut out = String::new();
    write_json(&obj, 0, &mut out);
    out
}

// ---------------------------------------------------------------------------
// Python repr and small text helpers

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
            c if !is_python_printable(c) => {
                if (c as u32) <= 0xff {
                    out.push_str(&format!("\\x{:02x}", c as u32));
                } else if (c as u32) <= 0xffff {
                    out.push_str(&format!("\\u{:04x}", c as u32));
                } else {
                    out.push_str(&format!("\\U{:08x}", c as u32));
                }
            }
            c => out.push(c),
        }
    }
    out.push(quote);
    out
}

fn is_python_printable(c: char) -> bool {
    // Control and format characters are not printable in Python's repr;
    // ordinary letters, punctuation and spaces are.
    !c.is_control() && !matches!(c, '\u{2028}' | '\u{2029}')
}

fn py_list_repr(items: &[String]) -> String {
    let parts: Vec<String> = items.iter().map(|s| py_repr(s)).collect();
    format!("[{}]", parts.join(", "))
}

fn is_py_space(c: char) -> bool {
    c.is_whitespace() || ('\u{1c}'..='\u{1f}').contains(&c)
}

fn lstrip_py_ws(s: &str) -> &str {
    s.trim_start_matches(is_py_space)
}

fn rstrip_py_ws(s: &str) -> &str {
    s.trim_end_matches(is_py_space)
}

fn valid_key(key: &str) -> bool {
    if key.is_empty() {
        return false;
    }
    for seg in key.split('.') {
        if seg.is_empty() || !seg.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
            return false;
        }
    }
    true
}

fn starts_hand_written(key: &str) -> bool {
    HAND_WRITTEN.iter().any(|p| key.starts_with(p))
}

// ---------------------------------------------------------------------------
// string table checks

#[derive(Clone)]
struct LangEntry {
    text: String,
    rel: String,
}

fn read_language(root: &Path, code: &str, report: &mut Report) -> BTreeMap<String, LangEntry> {
    let mut table = BTreeMap::new();
    let folder = root.join("lang").join(code);
    if !folder.is_dir() {
        return table;
    }
    let mut paths: Vec<PathBuf> = Vec::new();
    if let Ok(rd) = fs::read_dir(&folder) {
        for entry in rd.flatten() {
            let path = entry.path();
            if path.file_name().and_then(|n| n.to_str()).map(|n| n.ends_with(".json")).unwrap_or(false) {
                paths.push(path);
            }
        }
    }
    paths.sort();
    for path in paths {
        let filename = path.file_name().unwrap().to_string_lossy().to_string();
        let rel = format!("lang/{code}/{filename}");
        let area = path.file_stem().and_then(|s| s.to_str()).unwrap_or("").to_string();
        let raw = match fs::read_to_string(&path) {
            Ok(s) => s,
            Err(e) => {
                report.error(&rel, &format!("unreadable: {e}"));
                continue;
            }
        };
        let (value, dups) = match parse_json(strip_bom(&raw)) {
            Ok(v) => v,
            Err(e) => {
                report.error(&rel, &format!("unreadable: {e}"));
                continue;
            }
        };
        for key in dups {
            report.error(&rel, &format!("`{key}` appears twice"));
        }
        let entries = match value {
            Json::Obj(entries) => entries,
            _ => {
                report.error(&rel, "not a JSON object");
                continue;
            }
        };
        for (jkey, val) in entries {
            let key = jkey.text;
            let val = match val {
                Json::Str(s) => s,
                _ => {
                    report.error(&rel, &format!("the value of `{key}` is not a string"));
                    continue;
                }
            };
            if jkey.bad_surrogate || val.bad_surrogate {
                report.error(&rel, &format!("`{key}` has a \\u escape of an unpaired surrogate"));
                continue;
            }
            let text = val.text;
            if !valid_key(&key) {
                report.error(&rel, &format!("`{key}` is not dot-separated segments of A-Z, a-z, 0-9 and _"));
            } else if key.split('.').next().unwrap_or("") != area {
                report.error(&rel, &format!("`{key}` does not start with `{area}.`, the file's area"));
            }
            if let Some(old) = table.get(&key) {
                report.error(&rel, &format!("`{key}` is also in {}", old.rel));
            }
            table.insert(key, LangEntry { text, rel: rel.clone() });
        }
    }
    table
}

fn comment_text(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let n = chars.len();
    let lead = chars.iter().take_while(|&&c| c == ' ').count();
    let trail = if lead < n {
        chars.iter().rev().take_while(|&&c| c == ' ').count()
    } else {
        0
    };
    let edge = |i: usize| i < lead || (trail > 0 && i >= n - trail);
    let starts_escape = |i: usize| -> bool {
        if i >= n {
            return true;
        }
        let c = chars[i];
        c == '\n' || c == '\r' || c == '\t' || matches!(c, 'n' | 'r' | 's' | 't' | '\\') || edge(i)
    };
    let mut out = String::new();
    for (i, &c) in chars.iter().enumerate() {
        if edge(i) {
            out.push_str("\\s");
        } else if c == '\n' {
            out.push_str("\\n");
        } else if c == '\r' {
            out.push_str("\\r");
        } else if c == '\t' {
            out.push_str("\\t");
        } else if c == '\\' && starts_escape(i + 1) {
            out.push_str("\\\\");
        } else {
            out.push(c);
        }
    }
    out
}

fn call_keys(kind: &str, key: &str) -> Vec<String> {
    if kind == "trn" {
        PLURAL_FORMS.iter().map(|f| format!("{key}.{f}")).collect()
    } else {
        vec![key.to_string()]
    }
}

fn plural_bases(table: &BTreeMap<String, LangEntry>, report: &mut Report, code: &str) {
    let mut bases: BTreeMap<String, (BTreeSet<String>, String)> = BTreeMap::new();
    for (key, entry) in table {
        let (base, form) = match key.rsplit_once('.') {
            Some((b, f)) => (b, f),
            None => ("", key.as_str()),
        };
        if !base.is_empty() && PLURAL_FORMS.contains(&form) {
            let slot = bases.entry(base.to_string()).or_insert_with(|| (BTreeSet::new(), entry.rel.clone()));
            slot.0.insert(form.to_string());
        }
    }
    for (base, (forms, rel)) in bases {
        let missing: Vec<String> = PLURAL_FORMS
            .iter()
            .filter(|f| !forms.contains(**f))
            .map(|f| format!("`.{f}`"))
            .collect();
        if !missing.is_empty() {
            report.error(
                &rel,
                &format!("plural `{base}` has no {} in lang/{code}", missing.join(", ")),
            );
        }
    }
}

fn white_space(c: char) -> bool {
    let cp = c as u32;
    matches!(cp, 0x9 | 0xa | 0xb | 0xc | 0xd | 0x20 | 0x85 | 0xa0 | 0x1680 | 0x2028 | 0x2029 | 0x202f | 0x205f | 0x3000)
        || (0x2000..=0x200A).contains(&cp)
}

fn norm(name: &str) -> String {
    name.chars().filter(|c| !white_space(*c)).collect::<String>().to_lowercase()
}

struct ModuleNames {
    names: Option<String>,
    settings: BTreeMap<String, String>,
}

fn module_names(
    english: &BTreeMap<String, LangEntry>,
    russian: &BTreeMap<String, LangEntry>,
    report: &mut Report,
) {
    let mut modules: BTreeMap<String, ModuleNames> = BTreeMap::new();
    for key in english.keys() {
        let parts: Vec<&str> = key.split('.').collect();
        if parts.first().copied() != Some("modules")
            || parts.last().copied() != Some("name")
            || starts_hand_written(key)
        {
            continue;
        }
        if parts.len() == 3 {
            let m = modules
                .entry(parts[1].to_string())
                .or_insert_with(|| ModuleNames { names: None, settings: BTreeMap::new() });
            m.names = Some(key.clone());
        } else if parts.len() == 4 {
            let m = modules
                .entry(parts[1].to_string())
                .or_insert_with(|| ModuleNames { names: None, settings: BTreeMap::new() });
            m.settings.insert(parts[2].to_string(), key.clone());
        }
    }

    fn names_for(
        key: &str,
        english: &BTreeMap<String, LangEntry>,
        russian: &BTreeMap<String, LangEntry>,
    ) -> Vec<(&'static str, String)> {
        let mut out = Vec::new();
        if let Some(e) = english.get(key) {
            out.push(("English", norm(&e.text)));
        }
        if let Some(r) = russian.get(key) {
            if !r.text.is_empty() {
                out.push(("Russian", norm(&r.text)));
            }
        }
        out
    }

    fn clashes(
        rows: &BTreeMap<String, String>,
        what: &str,
        english: &BTreeMap<String, LangEntry>,
        russian: &BTreeMap<String, LangEntry>,
        report: &mut Report,
    ) {
        for (label, key) in rows {
            let rkey = match russian.get(key) {
                Some(r) if !r.text.is_empty() => r,
                _ => continue,
            };
            let mine = norm(&rkey.text);
            for (other, other_key) in rows {
                if other == label {
                    continue;
                }
                for (lang, name) in names_for(other_key, english, russian) {
                    if name == mine {
                        report.error(
                            &rkey.rel,
                            &format!(
                                "`{key}` ({}) is the {lang} name of {what} `{other}` once whitespace and case are dropped, so a command could not tell them apart",
                                py_repr(&rkey.text)
                            ),
                        );
                    }
                }
            }
        }
    }

    let module_rows: BTreeMap<String, String> = modules
        .iter()
        .filter_map(|(index, m)| m.names.as_ref().map(|k| (index.clone(), k.clone())))
        .collect();
    clashes(&module_rows, "module", english, russian, report);
    for (index, m) in &modules {
        clashes(&m.settings, &format!("`{index}`'s setting"), english, russian, report);
    }
}

fn placeholders(text: &str) -> BTreeMap<String, usize> {
    let chars: Vec<char> = text.chars().collect();
    let mut out = BTreeMap::new();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] != '%' {
            i += 1;
            continue;
        }
        if i + 1 < chars.len() && chars[i + 1] == '%' {
            i += 2;
            continue;
        }
        if i + 1 < chars.len() && chars[i + 1] == 's' {
            *out.entry("%s".to_string()).or_insert(0) += 1;
            i += 2;
            continue;
        }
        // %\d+\$s
        let mut j = i + 1;
        while j < chars.len() && chars[j].is_ascii_digit() {
            j += 1;
        }
        if j > i + 1 && j + 1 < chars.len() && chars[j] == '$' && chars[j + 1] == 's' {
            let m: String = chars[i..j + 2].iter().collect();
            *out.entry(m).or_insert(0) += 1;
            i = j + 2;
            continue;
        }
        i += 1;
    }
    out
}

fn placeholder_list(c: &BTreeMap<String, usize>) -> Vec<String> {
    let mut out = Vec::new();
    for (k, n) in c {
        for _ in 0..*n {
            out.push(k.clone());
        }
    }
    out
}

// ---------------------------------------------------------------------------
// Rust source scanning and tokenizer

fn find_use_matches(text: &str) -> Vec<(usize, Option<String>, String)> {
    // Returns (byte offset, kind or None for Key::of, key).
    let mut out = Vec::new();
    let mut i = 0usize;
    let len = text.len();
    while i < len {
        let c = text[i..].chars().next().unwrap();
        if c == 't' || c == 'K' {
            if let Some((end, kind, key)) = match_use_at(text, i) {
                out.push((i, kind, key));
                i = end;
                continue;
            }
        }
        i += c.len_utf8();
    }
    out
}

fn skip_py_ws(text: &str, mut i: usize) -> usize {
    while i < text.len() {
        let c = text[i..].chars().next().unwrap();
        if is_py_space(c) {
            i += c.len_utf8();
        } else {
            break;
        }
    }
    i
}

fn capture_quoted(text: &str, i: usize) -> Option<(usize, String)> {
    // i points at opening quote; returns (end byte after closing quote, contents)
    if !text[i..].starts_with('"') {
        return None;
    }
    let start = i + 1;
    let mut j = start;
    while j < text.len() {
        let c = text[j..].chars().next().unwrap();
        if c == '"' {
            return Some((j + 1, text[start..j].to_string()));
        }
        if c == '\\' {
            return None;
        }
        j += c.len_utf8();
    }
    None
}

fn match_use_at(text: &str, i: usize) -> Option<(usize, Option<String>, String)> {
    // alt 1: (?<![A-Za-z0-9_])(tr|trf|trn)!\(\s*"([^"\\]*)"|Key::of\(\s*"([^"\\]*)"`
    if text[i..].starts_with("Key::of(") {
        // alt 2 does not carry the lookbehind
        let mut p = i + "Key::of(".len();
        p = skip_py_ws(text, p);
        if let Some((end, key)) = capture_quoted(text, p) {
            return Some((end, None, key));
        }
        return None;
    }
    // alt 1 lookbehind
    if i > 0 {
        let prev = text[..i].chars().next_back().unwrap();
        if prev.is_ascii_alphanumeric() || prev == '_' {
            return None;
        }
    }
    let kind = if text[i..].starts_with("trf!") {
        "trf"
    } else if text[i..].starts_with("trn!") {
        "trn"
    } else if text[i..].starts_with("tr!") {
        "tr"
    } else {
        return None;
    };
    let mut p = i + kind.len() + 1;
    if !text[p..].starts_with('(') {
        return None;
    }
    p += 1;
    p = skip_py_ws(text, p);
    let (end, key) = capture_quoted(text, p)?;
    Some((end, Some(kind.to_string()), key))
}

fn scan_file(path: &Path) -> Result<(Vec<String>, BTreeMap<usize, Vec<(String, String)>>), String> {
    let text = fs::read_to_string(path).map_err(|e| e.to_string())?;
    let lines: Vec<String> = text.split('\n').map(|s| s.to_string()).collect();
    let mut starts: Vec<usize> = vec![0];
    for line in &lines {
        let last = *starts.last().unwrap();
        starts.push(last + line.len() + 1);
    }
    let mut uses: BTreeMap<usize, Vec<(String, String)>> = BTreeMap::new();
    for (pos, kind, key) in find_use_matches(&text) {
        let mut lo = 0usize;
        let mut hi = lines.len().saturating_sub(1);
        while lo < hi {
            let mid = (lo + hi + 1) / 2;
            if starts[mid] <= pos {
                lo = mid;
            } else {
                hi = mid - 1;
            }
        }
        if lstrip_py_ws(&lines[lo]).starts_with("//") {
            continue;
        }
        let entry = uses.entry(lo).or_default();
        match kind {
            Some(k) => entry.push((k, key)),
            None => entry.push(("Key::of".to_string(), key)),
        }
    }
    Ok((lines, uses))
}

// Rust tokenizer -- faithful port of lang.py's tokenize()

#[derive(Clone, Debug, PartialEq, Eq)]
enum TokKind {
    Str,
    Char,
    Ident,
    Num,
    Punct,
}

#[derive(Clone, Debug)]
struct Tok {
    kind: TokKind,
    text: String,
    line: usize,
}

fn unescape(body: &str, line: usize) -> Result<String, String> {
    let chars: Vec<char> = body.chars().collect();
    let mut out = String::new();
    let mut i = 0usize;
    let n = chars.len();
    while i < n {
        let c = chars[i];
        if c != '\\' {
            out.push(c);
            i += 1;
            continue;
        }
        i += 1;
        if i >= n {
            return Err(format!("line {line}: a string ending in a lone backslash"));
        }
        let e = chars[i];
        i += 1;
        match e {
            'n' => out.push('\n'),
            'r' => out.push('\r'),
            't' => out.push('\t'),
            '\\' => out.push('\\'),
            '0' => out.push('\0'),
            '\'' => out.push('\''),
            '"' => out.push('"'),
            'x' => {
                if i + 2 > n {
                    return Err(format!("line {line}: invalid \\x escape"));
                }
                let s: String = chars[i..i + 2].iter().collect();
                let v = u32::from_str_radix(&s, 16).map_err(|_| format!("line {line}: invalid \\x escape"))?;
                out.push(char::from_u32(v).unwrap_or('\u{fffd}'));
                i += 2;
            }
            'u' => {
                let braced = i < n && chars[i] == '{';
                if braced {
                    i += 1;
                }
                let start = i;
                while i < n && chars[i] != '}' && (!braced || chars[i].is_ascii_hexdigit() || chars[i] == '_') {
                    i += 1;
                }
                if braced {
                    if i >= n || chars[i] != '}' {
                        return Err(format!("line {line}: invalid \\u escape"));
                    }
                } else if i - start != 4 {
                    return Err(format!("line {line}: invalid \\u escape"));
                }
                let s: String = chars[start..i].iter().filter(|&&c| c != '_').collect();
                let v = u32::from_str_radix(&s, 16).map_err(|_| format!("line {line}: invalid \\u escape"))?;
                out.push(char::from_u32(v).unwrap_or('\u{fffd}'));
                if braced { i += 1; }
            }
            '\n' | '\r' => {
                while i < n && matches!(chars[i], ' ' | '\t' | '\r' | '\n') {
                    i += 1;
                }
            }
            other => return Err(format!("line {line}: unknown escape `\\{other}`")),
        }
    }
    Ok(out)
}

fn tokenize(text: &str) -> Result<Vec<Tok>, String> {
    let mut toks = Vec::new();
    let mut i = 0usize;
    let n = text.len();
    let mut line = 1usize;
    while i < n {
        let c = text[i..].chars().next().unwrap();
        if c == '\n' {
            line += 1;
            i += 1;
            continue;
        }
        if is_py_space(c) {
            i += c.len_utf8();
            continue;
        }
        if text[i..].starts_with("//") {
            i = text[i..].find('\n').map(|k| i + k).unwrap_or(n);
            continue;
        }
        if text[i..].starts_with("/*") {
            let mut depth = 0usize;
            while i < n {
                if text[i..].starts_with("/*") {
                    depth += 1;
                    i += 2;
                } else if text[i..].starts_with("*/") {
                    depth = depth.saturating_sub(1);
                    i += 2;
                    if depth == 0 {
                        break;
                    }
                } else {
                    let ch = text[i..].chars().next().unwrap();
                    if ch == '\n' {
                        line += 1;
                    }
                    i += ch.len_utf8();
                }
            }
            continue;
        }
        if c == '"' || (c == 'b' && text[i..].starts_with("b\"")) {
            let start_line = line;
            let body_start = i + if c == 'b' { 2 } else { 1 };
            let mut j = body_start;
            while j < n {
                let cj = text[j..].chars().next().unwrap();
                if cj == '"' {
                    break;
                }
                if cj == '\\' {
                    j += 1;
                    if j < n {
                        let ck = text[j..].chars().next().unwrap();
                        if ck == '\n' {
                            line += 1;
                        }
                        j += ck.len_utf8();
                    }
                } else {
                    if cj == '\n' {
                        line += 1;
                    }
                    j += cj.len_utf8();
                }
            }
            if j >= n {
                return Err(format!("line {start_line}: a string that never ends"));
            }
            let body = &text[body_start..j];
            toks.push(Tok { kind: TokKind::Str, text: unescape(body, start_line)?, line: start_line });
            i = j + 1;
            continue;
        }
        // raw string: b?r#*"
        if c == 'r' || c == 'b' {
            let prev_ok = if i == 0 {
                true
            } else {
                let prev = text[..i].chars().next_back().unwrap();
                !(prev.is_alphanumeric() || prev == '_')
            };
            if prev_ok {
                // check within next 70 Python chars: b?r#*"
                let mut p = i;
                if text[p..].starts_with('b') {
                    p += 1;
                }
                if p < n && text[p..].starts_with('r') {
                    p += 1;
                    let mut hashes = 0usize;
                    while p < n && text[p..].starts_with('#') {
                        p += 1;
                        hashes += 1;
                    }
                    if p < n && text[p..].starts_with('"') {
                        let prefix_chars = text[i..p].chars().count() + 1;
                        if prefix_chars <= 70 {
                            let hash_str = "#".repeat(hashes);
                            let start = p + 1;
                            let pat = format!("\"{hash_str}");
                            let end = match text[start..].find(&pat) {
                                Some(k) => start + k,
                                None => return Err(format!("line {line}: a raw string that never ends")),
                            };
                            let body = &text[start..end];
                            toks.push(Tok { kind: TokKind::Str, text: body.to_string(), line });
                            line += body.matches('\n').count();
                            i = end + 1 + hash_str.len();
                            continue;
                        }
                    }
                }
            }
        }
        if c == '\'' {
            if let Some(end) = match_char_literal(text, i) {
                toks.push(Tok { kind: TokKind::Char, text: text[i..end].to_string(), line });
                i = end;
                continue;
            } else {
                toks.push(Tok { kind: TokKind::Punct, text: "'".to_string(), line });
                i += 1;
                continue;
            }
        }
        if (c.is_ascii_alphabetic() || c == '_') || text[i..].starts_with("r#") {
            // (?:r#)?[A-Za-z_][A-Za-z0-9_]*
            let start = i;
            let mut p = i;
            if text[p..].starts_with("r#") {
                let after = p + 2;
                if after < n {
                    let cn = text[after..].chars().next().unwrap();
                    if cn.is_ascii_alphabetic() || cn == '_' {
                        p = after;
                    }
                }
            }
            let first = text[p..].chars().next().unwrap();
            if first.is_ascii_alphabetic() || first == '_' {
                p += 1;
                while p < n {
                    let b = text.as_bytes()[p];
                    if b.is_ascii_alphanumeric() || b == b'_' {
                        p += 1;
                    } else {
                        break;
                    }
                }
                toks.push(Tok { kind: TokKind::Ident, text: text[start..p].to_string(), line });
                i = p;
                continue;
            }
        }
        if c.is_ascii_digit() {
            let start = i;
            let mut p = i + 1;
            while p < n {
                let b = text.as_bytes()[p];
                if b.is_ascii_alphanumeric() || b == b'_' {
                    p += 1;
                } else {
                    break;
                }
            }
            if p + 1 < n && text.as_bytes()[p] == b'.' && text.as_bytes()[p + 1].is_ascii_digit() {
                p += 1;
                while p < n {
                    let b = text.as_bytes()[p];
                    if b.is_ascii_alphanumeric() || b == b'_' {
                        p += 1;
                    } else {
                        break;
                    }
                }
            }
            toks.push(Tok { kind: TokKind::Num, text: text[start..p].to_string(), line });
            i = p;
            continue;
        }
        toks.push(Tok { kind: TokKind::Punct, text: c.to_string(), line });
        i += c.len_utf8();
    }
    Ok(toks)
}

fn match_char_literal(text: &str, i: usize) -> Option<usize> {
    // pattern: '(?:\\(?:u\{[0-9A-Fa-f_]+\}|x[0-9A-Fa-f]{2}|.)|[^\\'])' at i
    let mut p = i;
    if !text[p..].starts_with('\'') {
        return None;
    }
    p += 1;
    if p >= text.len() {
        return None;
    }
    let c = text[p..].chars().next().unwrap();
    if c == '\\' {
        p += 1;
        if p >= text.len() {
            return None;
        }
        let e = text[p..].chars().next().unwrap();
        if e == 'u' && text[p..].starts_with("u{") {
            p += 2;
            let mut count = 0usize;
            while p < text.len() {
                let h = text[p..].chars().next().unwrap();
                if h.is_ascii_hexdigit() || h == '_' {
                    p += 1;
                    count += 1;
                } else {
                    break;
                }
            }
            if count == 0 || !text[p..].starts_with('}') {
                return None;
            }
            p += 1;
        } else if e == 'x' {
            p += 1;
            let mut count = 0usize;
            while count < 2 && p < text.len() {
                let h = text[p..].chars().next().unwrap();
                if h.is_ascii_hexdigit() {
                    p += h.len_utf8();
                    count += 1;
                } else {
                    break;
                }
            }
            if count != 2 {
                return None;
            }
        } else {
            if e == '\n' {
                return None;
            }
            p += e.len_utf8();
        }
    } else if c != '\'' && c != '\\' {
        p += c.len_utf8();
    } else {
        return None;
    }
    if !text[p.min(text.len())..].starts_with('\'') {
        return None;
    }
    p += 1;
    Some(p)
}

// Cursor

struct Cursor<'a> {
    toks: &'a [Tok],
    at: usize,
    where_: &'a str,
}

impl<'a> Cursor<'a> {
    fn new(toks: &'a [Tok], where_: &'a str) -> Self {
        Self { toks, at: 0, where_ }
    }

    fn peek(&self, ahead: usize) -> Option<&'a Tok> {
        let i = self.at + ahead;
        self.toks.get(i)
    }

    fn fail(&self, what: &str) -> String {
        match self.peek(0) {
            Some(tok) => format!("{}:{}: {what}, found {}", self.where_, tok.line, py_repr(&tok.text)),
            None => format!("{}:end: {what}, found 'the end'", self.where_),
        }
    }

    fn is_punct(&self, text: &str, ahead: usize) -> bool {
        match self.peek(ahead) {
            Some(tok) => tok.kind == TokKind::Punct && tok.text == text,
            None => false,
        }
    }

    fn is_ident(&self, text: Option<&str>, ahead: usize) -> bool {
        match self.peek(ahead) {
            Some(tok) => tok.kind == TokKind::Ident && text.map(|t| tok.text == t).unwrap_or(true),
            None => false,
        }
    }

    fn punct(&mut self, text: &str) -> Result<(), String> {
        if !self.is_punct(text, 0) {
            return Err(self.fail(&format!("expected `{text}`")));
        }
        self.at += 1;
        Ok(())
    }

    fn ident(&mut self) -> Result<String, String> {
        if !self.is_ident(None, 0) {
            return Err(self.fail("expected an identifier"));
        }
        let tok = &self.toks[self.at];
        self.at += 1;
        if tok.text.starts_with("r#") {
            return Err(format!("{}:{}: `{}` cannot be a key segment", self.where_, tok.line, tok.text));
        }
        Ok(tok.text.clone())
    }

    fn string(&mut self) -> Result<String, String> {
        match self.peek(0) {
            Some(tok) if tok.kind == TokKind::Str => {
                self.at += 1;
                Ok(tok.text.clone())
            }
            _ => Err(self.fail("expected a string literal")),
        }
    }

    fn group(&mut self, open_: char, close: char) -> Result<&'a [Tok], String> {
        self.punct(&open_.to_string())?;
        let mut depth = 0usize;
        let start = self.at;
        let pairs: Vec<(char, char)> = if open_ == '<' {
            vec![('<', '>')]
        } else {
            vec![('(', ')'), ('[', ']'), ('{', '}')]
        };
        loop {
            let tok = match self.peek(0) {
                Some(t) => t,
                None => return Err(self.fail(&format!("no `{close}` for this `{open_}`"))),
            };
            if tok.kind == TokKind::Punct {
                if depth == 0 && tok.text == close.to_string() {
                    let inner = &self.toks[start..self.at];
                    self.at += 1;
                    return Ok(inner);
                }
                if let Some(tc) = tok.text.chars().next() {
                    if pairs.iter().any(|(o, _)| *o == tc) {
                        depth += 1;
                    } else if pairs.iter().any(|(_, c)| *c == tc) {
                        depth = depth.saturating_sub(1);
                    }
                }
            }
            self.at += 1;
        }
    }

    fn skip_attributes(&mut self) -> Result<(), String> {
        while self.is_punct("#", 0) {
            self.at += 1;
            if self.is_punct("!", 0) {
                self.at += 1;
            }
            self.group('[', ']')?;
        }
        Ok(())
    }
}

fn find_invocations(toks: &[Tok], name: &str) -> Vec<usize> {
    let mut found = Vec::new();
    if toks.len() < 3 {
        return found;
    }
    for i in 0..toks.len() - 2 {
        let a = &toks[i];
        let b = &toks[i + 1];
        let c = &toks[i + 2];
        if a.kind == TokKind::Ident
            && a.text == name
            && b.kind == TokKind::Punct
            && b.text == "!"
            && c.kind == TokKind::Punct
            && c.text == "{"
        {
            found.push(i + 2);
        }
    }
    found
}

fn field_string(body: &[Tok], field: &str, where_: &str) -> Result<String, String> {
    let mut depth: i32 = 0;
    for (i, tok) in body.iter().enumerate() {
        if tok.kind == TokKind::Punct && matches!(tok.text.as_str(), "(" | "[" | "{") {
            depth += 1;
        } else if tok.kind == TokKind::Punct && matches!(tok.text.as_str(), ")" | "]" | "}") {
            depth -= 1;
        } else if depth == 0 && tok.kind == TokKind::Ident && tok.text == field {
            if i + 2 < body.len() && body[i + 1].text == ":" && body[i + 2].kind == TokKind::Str {
                return Ok(body[i + 2].text.clone());
            }
        }
    }
    Err(format!("{where_}: no `{field}: \"...\"` in the row's fields"))
}

#[derive(Clone, Default)]
struct Setting {
    konst: String,
    name: String,
    tip: String,
    kind: String,
    enum_name: Option<String>,
    text: Option<String>,
    hint: Option<String>,
}

#[derive(Clone, Default)]
struct Module {
    id: String,
    index: String,
    desc: String,
    settings: Vec<Setting>,
}

fn read_modules_table(root: &Path) -> Result<Vec<Module>, String> {
    let rel = "src/modules/registry.rs";
    let path = root.join("src/modules/registry.rs");
    let text = fs::read_to_string(&path).map_err(|e| e.to_string())?;
    let toks = tokenize(&text)?;
    let starts = find_invocations(&toks, "modules");
    if starts.len() != 1 {
        return Err(format!("{rel}: expected one `modules! {{ ... }}` invocation, found {}", starts.len()));
    }
    let mut outer = Cursor::new(&toks, rel);
    outer.at = starts[0];
    let body = outer.group('{', '}')?;
    let mut c = Cursor::new(body, rel);
    let mut modules = Vec::new();
    while c.peek(0).is_some() {
        let mut module = Module::default();
        module.id = c.ident()?;
        c.punct("/")?;
        module.index = c.ident()?;
        c.punct(":")?;
        c.ident()?;
        c.punct(",")?;
        c.ident()?;
        c.punct(",")?;
        module.desc = c.string()?;
        if c.is_ident(Some("if"), 0) {
            c.at += 1;
            if !c.is_ident(Some("built"), 0) {
                return Err(c.fail("expected `built` after `if`"));
            }
            c.at += 1;
            c.group('(', ')')?;
        }
        let rows_toks = c.group('{', '}')?;
        let mut rows = Cursor::new(rows_toks, rel);
        let mut settings = Vec::new();
        while rows.peek(0).is_some() {
            let mut row = Setting::default();
            row.konst = rows.ident()?;
            rows.punct(":")?;
            row.name = rows.string()?;
            rows.punct(",")?;
            row.tip = rows.string()?;
            rows.punct(",")?;
            row.kind = rows.ident()?;
            if rows.is_punct("<", 0) {
                let ty = rows.group('<', '>')?;
                let idents: Vec<&str> = ty
                    .iter()
                    .filter(|t| t.kind == TokKind::Ident)
                    .map(|t| t.text.as_str())
                    .collect();
                if idents.is_empty() {
                    return Err(rows.fail("expected a type inside `<...>`"));
                }
                row.enum_name = Some(idents.last().unwrap().to_string());
            }
            let fields = rows.group('{', '}')?;
            let where_ = format!("{rel}:{}", fields.first().map(|t| t.line.to_string()).unwrap_or_else(|| "?".to_string()));
            if row.kind == "Button" {
                row.text = Some(field_string(fields, "text", &where_)?);
            } else if row.kind == "Text" {
                row.hint = Some(field_string(fields, "hint", &where_)?);
            }
            if rows.is_ident(Some("if"), 0) {
                rows.at += 1;
                while !rows.is_punct(";", 0) {
                    let tok = match rows.peek(0) {
                        Some(t) => t,
                        None => return Err(rows.fail("expected `;` after the `if` condition")),
                    };
                    if tok.kind == TokKind::Punct && matches!(tok.text.as_str(), "(" | "[" | "{") {
                        let open_ = tok.text.chars().next().unwrap();
                        let close = match open_ {
                            '(' => ')',
                            '[' => ']',
                            '{' => '}',
                            _ => unreachable!(),
                        };
                        rows.group(open_, close)?;
                    } else {
                        rows.at += 1;
                    }
                }
            }
            rows.punct(";")?;
            settings.push(row);
        }
        module.settings = settings;
        modules.push(module);
    }
    Ok(modules)
}

#[derive(Clone)]
struct EnumDef {
    name: String,
    variants: Vec<(String, String)>,
    rel: String,
}

fn collect_rs_files(dir: &Path, out: &mut Vec<PathBuf>) {
    if let Ok(rd) = fs::read_dir(dir) {
        for entry in rd.flatten() {
            let path = entry.path();
            let ft = match entry.file_type() {
                Ok(t) => t,
                Err(_) => continue,
            };
            if ft.is_dir() {
                collect_rs_files(&path, out);
            } else if ft.is_file() && path.extension().and_then(|s| s.to_str()) == Some("rs") {
                out.push(path);
            }
        }
    }
}

fn read_options(root: &Path) -> Result<Vec<EnumDef>, String> {
    let mut files = Vec::new();
    collect_rs_files(&root.join("src/modules"), &mut files);
    files.sort();
    let mut enums: Vec<EnumDef> = Vec::new();
    for path in files {
        let rel = path
            .strip_prefix(root)
            .unwrap_or(&path)
            .to_string_lossy()
            .replace('\\', "/");
        let text = fs::read_to_string(&path).map_err(|e| e.to_string())?;
        let toks = tokenize(&text)?;
        for start in find_invocations(&toks, "options") {
            let mut outer = Cursor::new(&toks, &rel);
            outer.at = start;
            let body = outer.group('{', '}')?;
            let mut c = Cursor::new(body, &rel);
            c.skip_attributes()?;
            if c.is_ident(Some("pub"), 0) {
                c.at += 1;
                if c.is_punct("(", 0) {
                    c.group('(', ')')?;
                }
            }
            if !c.is_ident(Some("enum"), 0) {
                return Err(c.fail("expected `enum`"));
            }
            c.at += 1;
            let name = c.ident()?;
            let variants_toks = c.group('{', '}')?;
            let mut v = Cursor::new(variants_toks, &rel);
            let mut variants: Vec<(String, String)> = Vec::new();
            while v.peek(0).is_some() {
                v.skip_attributes()?;
                let variant = v.ident()?;
                v.punct("=")?;
                let label = v.string()?;
                variants.push((variant, label));
                if v.is_punct(",", 0) {
                    v.at += 1;
                }
            }
            if let Some(existing) = enums.iter().find(|e| e.name == name) {
                if existing.variants != variants {
                    return Err(format!(
                        "{rel}: `{name}` is also an options enum in {} with other labels; the two would share `options.{name}.*` keys",
                        existing.rel
                    ));
                }
            } else {
                enums.push(EnumDef { name, variants, rel: rel.clone() });
            }
        }
    }
    Ok(enums)
}

// ---------------------------------------------------------------------------
// generation, check and sync

#[derive(Default)]
struct Counts {
    map: BTreeMap<String, usize>,
}

impl Counts {
    fn add(&mut self, key: &str) {
        *self.map.entry(key.to_string()).or_insert(0) += 1;
    }
    fn get(&self, key: &str) -> usize {
        *self.map.get(key).unwrap_or(&0)
    }
}

struct Generated {
    modules: Vec<(String, String)>,
    options: Vec<(String, String)>,
}

fn generate(root: &Path) -> Result<(Generated, Counts), String> {
    let modules = read_modules_table(root)?;
    let enums = read_options(root)?;
    let mut out = Generated { modules: Vec::new(), options: Vec::new() };
    let mut counts = Counts::default();

    fn put(out: &mut Generated, area: &str, key: &str, text: &str) -> Result<(), String> {
        if starts_hand_written(key) {
            return Err(format!(
                "`{key}` would be generated, but keys under {} are hand-written",
                HAND_WRITTEN.join(", ")
            ));
        }
        let target = if area == "modules" { &mut out.modules } else { &mut out.options };
        if target.iter().any(|(k, _)| k == key) {
            return Err(format!("`{key}` is generated twice"));
        }
        if !valid_key(key) {
            return Err(format!("`{key}` is not a valid key"));
        }
        target.push((key.to_string(), text.to_string()));
        Ok(())
    }

    for m in &modules {
        let base = format!("modules.{}", m.index);
        put(&mut out, "modules", &format!("{base}.name"), &m.id)?;
        put(&mut out, "modules", &format!("{base}.desc"), &m.desc)?;
        counts.add("modules");
        for s in &m.settings {
            let row = format!("{base}.{}", s.konst);
            put(&mut out, "modules", &format!("{row}.name"), &s.name)?;
            put(&mut out, "modules", &format!("{row}.tip"), &s.tip)?;
            counts.add("settings");
            if s.kind == "Button" {
                put(&mut out, "modules", &format!("{row}.text"), s.text.as_deref().unwrap_or(""))?;
                counts.add("buttons");
            } else if s.kind == "Text" {
                put(&mut out, "modules", &format!("{row}.hint"), s.hint.as_deref().unwrap_or(""))?;
                counts.add("texts");
            } else if s.kind == "Enum" {
                let enum_name = s.enum_name.as_deref().unwrap_or("");
                if !enums.iter().any(|e| e.name == enum_name) {
                    return Err(format!("{base}.{}: `Enum<{enum_name}>` is not an options! enum under src/modules/", s.konst));
                }
                counts.add("enum settings");
            }
        }
    }
    for e in &enums {
        for (variant, label) in &e.variants {
            put(&mut out, "options", &format!("options.{}.{variant}", e.name), label)?;
            counts.add("options");
        }
        counts.add("enums");
    }
    Ok((out, counts))
}

struct Wanted {
    path: PathBuf,
    rel: String,
    text: String,
}

fn upsert_json(table: &mut Vec<(String, Json)>, key: String, value: Json) {
    if let Some(pos) = table.iter().position(|(k, _)| *k == key) {
        table[pos].1 = value;
    } else {
        table.push((key, value));
    }
}

fn wanted_files(generated: &Generated, report: &mut Report, root: &Path) -> Vec<(String, Wanted)> {
    let mut wanted = Vec::new();
    for area in GENERATED_AREAS {
        let rel = format!("lang/{ENGLISH}/{area}.json");
        let path = root.join(&rel);
        let mut table: Vec<(String, Json)> = Vec::new();
        if path.is_file() {
            let raw = match fs::read_to_string(&path) {
                Ok(s) => s,
                Err(e) => {
                    report.error(&rel, &format!("unreadable, so not regenerated: {e}"));
                    continue;
                }
            };
            let (value, _dups) = match parse_json(strip_bom(&raw)) {
                Ok(v) => v,
                Err(e) => {
                    report.error(&rel, &format!("unreadable, so not regenerated: {e}"));
                    continue;
                }
            };
            let entries = match value {
                Json::Obj(entries) => entries,
                _ => {
                    report.error(&rel, "not a JSON object, so not regenerated");
                    continue;
                }
            };
            for (k, val) in entries {
                let _ = starts_hand_written(&k.text);
                upsert_json(&mut table, k.text, val);
            }
        }
        let pairs: &[(String, String)] = if area == "modules" { &generated.modules } else { &generated.options };
        for (k, v) in pairs {
            upsert_json(&mut table, k.clone(), Json::Str(JStr { text: v.clone(), bad_surrogate: false }));
        }
        let mut text = render_table(&table);
        text.push('\n');
        wanted.push((area.to_string(), Wanted { path, rel, text }));
    }
    wanted
}

fn check_generated(root: &Path, report: &mut Report) -> BTreeSet<String> {
    let (generated, _counts) = match generate(root) {
        Ok(v) => v,
        Err(e) => {
            report.error("tools/lang.py", &format!("cannot read the module table: {e}"));
            return BTreeSet::new();
        }
    };
    for (area, w) in wanted_files(&generated, report, root) {
        let rel = format!("lang/{ENGLISH}/{area}.json");
        let have = if w.path.is_file() { fs::read_to_string(&w.path).ok() } else { None };
        if have.as_deref() != Some(w.text.as_str()) {
            report.error(&rel, "out of date with the Rust source (run tools/lang.py sync)");
        }
    }
    let mut keys = BTreeSet::new();
    for (k, _) in generated.modules.iter().chain(generated.options.iter()) {
        keys.insert(k.clone());
    }
    keys
}

// built-in font extraction

fn find_font_char(row: &str) -> Option<char> {
    // regex: \(\s*'(\\'|\\\\|[^'\\])'\s*,
    let chars: Vec<char> = row.chars().collect();
    let n = chars.len();
    let mut i = 0usize;
    while i < n {
        if chars[i] != '(' {
            i += 1;
            continue;
        }
        let mut p = i + 1;
        while p < n && is_py_space(chars[p]) {
            p += 1;
        }
        if p >= n || chars[p] != '\'' {
            i += 1;
            continue;
        }
        p += 1;
        let captured: char;
        if p < n && chars[p] == '\\' {
            if p + 1 < n && (chars[p + 1] == '\'' || chars[p + 1] == '\\') {
                captured = chars[p + 1];
                p += 2;
            } else {
                i += 1;
                continue;
            }
        } else if p < n && chars[p] != '\'' && chars[p] != '\\' {
            captured = chars[p];
            p += 1;
        } else {
            i += 1;
            continue;
        }
        if p >= n || chars[p] != '\'' {
            i += 1;
            continue;
        }
        p += 1;
        while p < n && is_py_space(chars[p]) {
            p += 1;
        }
        if p < n && chars[p] == ',' {
            return Some(captured);
        }
        i += 1;
    }
    None
}

fn builtin_font_chars(root: &Path, report: &mut Report) -> Option<BTreeSet<char>> {
    let rel = "src/text/mod.rs";
    let text = match fs::read_to_string(root.join(rel)) {
        Ok(t) => t,
        Err(e) => {
            report.error(rel, &format!("unreadable: {e}"));
            return None;
        }
    };
    let mut chars = BTreeSet::new();
    for name in ["BUILTIN", "BUILTIN_ALIASES"] {
        let prefix = format!("const {name}: [");
        let mut pos = 0usize;
        let mut found: Option<String> = None;
        while pos <= text.len() {
            let line_end = text[pos..].find('\n').map(|k| pos + k).unwrap_or(text.len());
            let line = &text[pos..line_end];
            if line.starts_with(&prefix) {
                if line.ends_with("] = [") && line.find("] = [").is_some() {
                    let body_start = line_end + 1;
                    // find first subsequent line starting with "];"
                    let mut bpos = body_start;
                    while bpos <= text.len() {
                        let bend = text[bpos..].find('\n').map(|k| bpos + k).unwrap_or(text.len());
                        let bline = &text[bpos..bend];
                        if bline.starts_with("];") {
                            found = Some(text[body_start..bpos].to_string());
                            break;
                        }
                        if bend >= text.len() {
                            break;
                        }
                        bpos = bend + 1;
                    }
                    break;
                }
            }
            if line_end >= text.len() {
                break;
            }
            pos = line_end + 1;
        }
        let body = match found {
            Some(b) => b,
            None => {
                report.error(rel, &format!("no `const {name}` table to read the built-in font from"));
                return None;
            }
        };
        for row in body.split('\n') {
            if let Some(c) = find_font_char(row) {
                chars.insert(c);
            }
        }
    }
    Some(chars)
}

fn check_builtin_font(
    english: &BTreeMap<String, LangEntry>,
    russian: &BTreeMap<String, LangEntry>,
    report: &mut Report,
    root: &Path,
) {
    let chars = match builtin_font_chars(root, report) {
        Some(c) => c,
        None => return,
    };
    for table in [english, russian] {
        for (key, entry) in table {
            if key.split('.').next().unwrap_or("") != BUILTIN_FONT_AREA {
                continue;
            }
            let bad: BTreeSet<char> = entry.text.chars().filter(|c| !chars.contains(c)).collect();
            if !bad.is_empty() {
                let joined: String = bad.into_iter().collect();
                report.error(
                    &entry.rel,
                    &format!(
                        "`{key}` uses {}, which the built-in font of the install screen cannot draw (src/text/mod.rs `BUILTIN`)",
                        py_repr(&joined)
                    ),
                );
            }
        }
    }
}

fn comments_above(lines: &[String], index: usize) -> Vec<(usize, String)> {
    let mut found = Vec::new();
    let mut i = index as isize - 1;
    while i >= 0 {
        let line = &lines[i as usize];
        // ^(\s*)// en:(?: (.*))?$
        let chars: Vec<char> = line.chars().collect();
        let mut p = 0usize;
        while p < chars.len() && is_py_space(chars[p]) {
            p += 1;
        }
        let rest: String = chars[p..].iter().collect();
        if let Some(after) = rest.strip_prefix("// en:") {
            let val = if after.is_empty() {
                Some(String::new())
            } else if let Some(after_space) = after.strip_prefix(' ') {
                Some(after_space.to_string())
            } else {
                None
            };
            if let Some(v) = val {
                found.push((i as usize, v));
                i -= 1;
                continue;
            }
        }
        break;
    }
    found.reverse();
    found
}

fn collect_rust_src_files(root: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    collect_rs_files(&root.join("src"), &mut files);
    let mut rels: Vec<(PathBuf, PathBuf)> = files
        .into_iter()
        .map(|p| (p.strip_prefix(root).unwrap_or(&p).to_path_buf(), p))
        .collect();
    rels.sort_by(|a, b| a.0.cmp(&b.0));
    rels.into_iter().map(|(_, p)| p).collect()
}

fn rel_string(root: &Path, path: &Path) -> String {
    path.strip_prefix(root).unwrap_or(path).to_string_lossy().replace('\\', "/")
}

fn check(root: &Path) -> i32 {
    let mut report = Report::new();
    let english = read_language(root, ENGLISH, &mut report);
    let russian = read_language(root, RUSSIAN, &mut report);
    if english.is_empty() {
        report.error(&format!("lang/{ENGLISH}"), "no English table");
    }
    check_builtin_font(&english, &russian, &mut report, root);

    let mut used = check_generated(root, &mut report);
    for path in collect_rust_src_files(root) {
        let rel = rel_string(root, &path);
        let (lines, uses) = match scan_file(&path) {
            Ok(v) => v,
            Err(e) => {
                report.error(&rel, &format!("unreadable: {e}"));
                continue;
            }
        };
        for (index, calls) in &uses {
            let mut keys = Vec::new();
            for (kind, base) in calls {
                keys.extend(call_keys(kind, base));
            }
            for key in &keys {
                used.insert(key.clone());
                if !english.contains_key(key) {
                    report.error(&format!("{rel}:{}", index + 1), &format!("`{key}` is not in lang/{ENGLISH}"));
                }
            }
            if keys.iter().any(|k| !english.contains_key(k)) {
                continue;
            }
            let have: Vec<String> = comments_above(&lines, *index)
                .into_iter()
                .map(|(_, t)| rstrip_py_ws(&t).to_string())
                .collect();
            let want: Vec<String> = keys
                .iter()
                .map(|k| comment_text(&english.get(k).unwrap().text))
                .collect();
            if have != want {
                report.error(
                    &format!("{rel}:{}", index + 1),
                    &format!(
                        "the `// en:` comments above say {}, the table says {} (run tools/lang.py sync)",
                        py_list_repr(&have),
                        py_list_repr(&want)
                    ),
                );
            }
        }
    }

    for (key, entry) in &english {
        if !used.contains(key) {
            report.warn(&entry.rel, &format!("`{key}` is not used in src/"));
        }
    }
    plural_bases(&english, &mut report, ENGLISH);
    plural_bases(&russian, &mut report, RUSSIAN);
    module_names(&english, &russian, &mut report);

    for (key, entry) in &russian {
        let en = match english.get(key) {
            Some(e) => e,
            None => {
                report.error(&entry.rel, &format!("`{key}` is not in lang/{ENGLISH}"));
                continue;
            }
        };
        if entry.text.is_empty() && !en.text.is_empty() {
            report.error(
                &entry.rel,
                &format!("`{key}` is empty, English is {}; translate it or remove the row", py_repr(&en.text)),
            );
            continue;
        }
        let ph_ru = placeholders(&entry.text);
        let ph_en = placeholders(&en.text);
        if ph_ru != ph_en {
            report.error(
                &entry.rel,
                &format!(
                    "`{key}` has placeholders {}, English has {}",
                    py_list_repr(&placeholder_list(&ph_ru)),
                    py_list_repr(&placeholder_list(&ph_en))
                ),
            );
        }
    }

    let mut missing_areas: BTreeMap<String, usize> = BTreeMap::new();
    for (key, entry) in &english {
        if russian.is_empty() || russian.contains_key(key) || entry.text.is_empty() {
            continue;
        }
        let filename = Path::new(&entry.rel).file_name().and_then(|s| s.to_str()).unwrap_or("");
        if root.join("lang").join(RUSSIAN).join(filename).is_file() {
            report.warn(&format!("lang/{RUSSIAN}"), &format!("`{key}` has no Russian text ({})", entry.rel));
        } else {
            *missing_areas.entry(filename.to_string()).or_insert(0) += 1;
        }
    }
    for (name, count) in &missing_areas {
        report.warn(
            &format!("lang/{RUSSIAN}/{name}"),
            &format!("does not exist; {count} key(s) of lang/{ENGLISH}/{name} show in English"),
        );
    }

    println!("{} error(s), {} warning(s)", report.errors, report.warnings);
    if report.errors > 0 { 1 } else { 0 }
}

fn sync_generated(root: &Path, report: &mut Report) -> bool {
    let (generated, counts) = match generate(root) {
        Ok(v) => v,
        Err(e) => {
            report.error("tools/lang.py", &format!("cannot read the module table: {e}"));
            return false;
        }
    };
    for (area, w) in wanted_files(&generated, report, root) {
        let current = if w.path.is_file() { fs::read_to_string(&w.path).ok() } else { None };
        if current.as_deref() != Some(w.text.as_str()) {
            if let Err(e) = fs::write(&w.path, &w.text) {
                report.error(&w.rel, &format!("unreadable: {e}"));
                continue;
            }
            println!("updated {}", w.rel);
        }
        let _ = area;
    }
    println!(
        "generated: {} modules, {} settings ({} buttons, {} text fields, {} choices), {} options enums with {} options",
        counts.get("modules"),
        counts.get("settings"),
        counts.get("buttons"),
        counts.get("texts"),
        counts.get("enum settings"),
        counts.get("enums"),
        counts.get("options")
    );
    true
}

fn sync(root: &Path) -> i32 {
    let mut report = Report::new();
    if !sync_generated(root, &mut report) {
        println!("{} error(s)", report.errors);
        return 1;
    }
    let english = read_language(root, ENGLISH, &mut report);
    let mut changed_files = 0usize;
    for path in collect_rust_src_files(root) {
        let rel = rel_string(root, &path);
        let (lines, uses) = match scan_file(&path) {
            Ok(v) => v,
            Err(e) => {
                report.error(&rel, &format!("unreadable: {e}"));
                continue;
            }
        };
        if uses.is_empty() {
            continue;
        }
        let mut out = lines.clone();
        for (index, calls) in uses.iter().rev() {
            let mut keys = Vec::new();
            for (kind, base) in calls {
                keys.extend(call_keys(kind, base));
            }
            let missing: Vec<&String> = keys.iter().filter(|k| !english.contains_key(*k)).collect();
            if !missing.is_empty() {
                for k in missing {
                    report.warn(
                        &format!("{rel}:{}", index + 1),
                        &format!("`{k}` is not in lang/{ENGLISH}; comments left alone"),
                    );
                }
                continue;
            }
            let line = &lines[*index];
            let indent: String = line.chars().take_while(|c| is_py_space(*c)).collect();
            let want: Vec<String> = keys
                .iter()
                .map(|k| {
                    let c = comment_text(&english.get(k).unwrap().text);
                    rstrip_py_ws(&format!("{indent}// en: {c}")).to_string()
                })
                .collect();
            let above = comments_above(&lines, *index);
            let first = above.first().map(|(i, _)| *i).unwrap_or(*index);
            if lines[first..*index] != want {
                out.splice(first..*index, want);
            }
        }
        if out != lines {
            if fs::write(&path, out.join("\n")).is_err() {
                continue;
            }
            changed_files += 1;
            println!("updated {rel}");
        }
    }
    println!("{changed_files} file(s) updated, {} warning(s)", report.warnings);
    if report.errors > 0 { 1 } else { 0 }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let usage = "Check and annotate the client's own strings (lang/<code>/<area>.json).\n\n    tools/lang.py check\n    tools/lang.py sync";
    if args.len() != 2 || (args[1] != "check" && args[1] != "sync") {
        eprintln!("{usage}");
        std::process::exit(2);
    }
    let root = match std::env::current_dir() {
        Ok(p) => p,
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(2);
        }
    };
    if !root.join("lang").is_dir() || !root.join("src").is_dir() {
        eprintln!("run from the repository root (lang/ and src/ not found)");
        std::process::exit(2);
    }
    let code = if args[1] == "check" { check(&root) } else { sync(&root) };
    std::process::exit(code);
}