//! Strip the comments out of the JavaScript wasm-bindgen generates.
//!
//!     tools/rs_tool.sh js_strip web-output/default/site/torch-client.js

use std::env;
use std::fs;
use std::process;

const DOC: &str = "Strip the comments out of the JavaScript wasm-bindgen generates.\n\n    tools/rs_tool.sh js_strip web-output/default/site/torch-client.js";

const VALUE_ENDS: [char; 3] = [')', ']', '}'];
const REGEX_PRECEDES: [&str; 14] = [
    "return", "typeof", "instanceof", "in", "of", "new", "delete", "void", "throw", "case", "do",
    "else", "yield", "await",
];

fn fail(message: &str) -> ! {
    eprintln!("{}", message);
    process::exit(1);
}

fn comma_number(value: usize) -> String {
    let digits = value.to_string();
    let mut out = String::new();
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

fn opens_regex(text: &[char], at: usize) -> bool {
    let mut i = at as isize - 1;
    while i >= 0 && text[i as usize].is_whitespace() {
        i -= 1;
    }
    if i < 0 {
        return true;
    }
    let c = text[i as usize];
    if VALUE_ENDS.contains(&c) {
        return false;
    }
    if c.is_alphanumeric() || c == '_' || c == '$' {
        let end = i as usize + 1;
        while i >= 0 {
            let ch = text[i as usize];
            if ch.is_alphanumeric() || ch == '_' || ch == '$' {
                i -= 1;
            } else {
                break;
            }
        }
        let word: String = text[(i + 1) as usize..end].iter().collect();
        return REGEX_PRECEDES.contains(&word.as_str());
    }
    true
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    Code,
    Quote(char),
    Regex,
    Line,
    Block,
}

fn state_name(state: State) -> String {
    match state {
        State::Code => "code".to_string(),
        State::Quote(ch) => ch.to_string(),
        State::Regex => "regex".to_string(),
        State::Line => "line".to_string(),
        State::Block => "block".to_string(),
    }
}

fn strip(text: &str) -> Result<String, String> {
    let chars: Vec<char> = text.chars().collect();
    let end = chars.len();
    let mut out = String::new();
    let mut state = State::Code;
    let mut at_line_start = true;
    let mut at = 0usize;
    while at < end {
        let c = chars[at];
        let pair = if at + 1 < end {
            Some((c, chars[at + 1]))
        } else {
            None
        };
        match state {
            State::Code => {
                if pair == Some(('/', '/')) {
                    state = State::Line;
                    at += 2;
                    continue;
                }
                if pair == Some(('/', '*')) {
                    state = State::Block;
                    at += 2;
                    continue;
                }
                if c == '\n' {
                    if !at_line_start {
                        out.push(c);
                        at_line_start = true;
                    }
                    at += 1;
                    continue;
                }
                if at_line_start && (c == ' ' || c == '\t') {
                    at += 1;
                    continue;
                }
                at_line_start = false;
                if c == '\'' || c == '"' || c == '`' {
                    state = State::Quote(c);
                    out.push(c);
                    at += 1;
                    continue;
                }
                if c == '/' && opens_regex(&chars, at) {
                    state = State::Regex;
                    out.push(c);
                    at += 1;
                    continue;
                }
                out.push(c);
                at += 1;
            }
            State::Quote(quote) => {
                if c == '\\' {
                    out.push(c);
                    if at + 1 < end {
                        out.push(chars[at + 1]);
                    }
                    at += 2;
                    continue;
                }
                if c == quote {
                    state = State::Code;
                }
                out.push(c);
                at += 1;
            }
            State::Regex => {
                if c == '\\' {
                    out.push(c);
                    if at + 1 < end {
                        out.push(chars[at + 1]);
                    }
                    at += 2;
                    continue;
                }
                if c == '[' {
                    let mut close = at;
                    while close < end && chars[close] != ']' {
                        if chars[close] == '\\' {
                            close += 2;
                        } else {
                            close += 1;
                        }
                    }
                    let stop = (close + 1).min(end);
                    out.extend(&chars[at..stop]);
                    at = close + 1;
                    continue;
                }
                if c == '/' {
                    state = State::Code;
                }
                out.push(c);
                at += 1;
            }
            State::Line => {
                if c == '\n' {
                    state = State::Code;
                }
                at += 1;
            }
            State::Block => {
                if pair == Some(('*', '/')) {
                    state = State::Code;
                    at += 2;
                    continue;
                }
                at += 1;
            }
        }
    }
    if state != State::Code {
        return Err(format!("ended inside {}; the scan lost the grammar", state_name(state)));
    }
    Ok(out)
}

fn main() {
    let argv: Vec<String> = env::args().collect();
    if argv.len() < 2 {
        fail(DOC);
    }
    for path in &argv[1..] {
        let source = fs::read_to_string(path).unwrap_or_else(|err| fail(&format!("{}: {}", path, err)));
        let result = match strip(&source) {
            Ok(result) => result,
            Err(err) => fail(&err),
        };
        let result = result.trim_start_matches('\n').to_string();
        fs::write(path, result.as_bytes()).unwrap_or_else(|err| fail(&format!("{}: {}", path, err)));
        let before = source.len();
        let after = result.len();
        println!("    {}: {} -> {} bytes", path, comma_number(before), comma_number(after));
    }
}