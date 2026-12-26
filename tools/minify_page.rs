//! Strip `web/index.html` down to what a browser needs.
//!
//!     tools/rs_tool.sh minify_page web/index.html dist/index.html
//!     tools/rs_tool.sh minify_page --heartbeat web/index.html dist/index.html

use std::env;
use std::fs;
use std::process;

const DOC: &str = "Strip `web/index.html` down to what a browser needs.\n\n    tools/rs_tool.sh minify_page [--chromebook] [--apple] [--heartbeat[=PLATFORM]] web/index.html dist/index.html";

const PLATFORMS: [&str; 4] = ["web", "web-legit", "mobile-web", "mobile-web-legit"];

const HEARTBEAT: &str = r##"<script>(()=>{const u='https://presence-api.xpncvr.workers.dev/api/presence';let id;try{id=localStorage.getItem('playerId');if(!id){id=crypto.randomUUID();localStorage.setItem('playerId',id)}}catch{id=crypto.randomUUID()}let t;const beat=()=>fetch(u,{method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify({id,platform:'PLATFORM'})}).then(r=>r.json()).then(d=>{if(d.beat===false)clearInterval(t)}).catch(()=>{});beat();t=setInterval(beat,300000)})()</script>"##;

const INSTALLABLE: &str = r##"<link rel="manifest" href="manifest.webmanifest">
<meta name="theme-color" content="#000000">"##;

const CHROMEBOOK: &str =
    r##"<script>if ("serviceWorker" in navigator) navigator.serviceWorker.register("./sw.js");</script>"##;

const APPLE_HEAD: &str = r##"<meta name="apple-mobile-web-app-capable" content="yes">
<meta name="mobile-web-app-capable" content="yes">
<meta name="apple-mobile-web-app-status-bar-style" content="black-translucent">
<meta name="apple-mobile-web-app-title" content="Torch">
<link rel="apple-touch-icon" href="icon-192.png">"##;

const APPLE_TAIL: &str = r##"<style>
html, body { height: 100dvh; }
body {
box-sizing: border-box;
padding: env(safe-area-inset-top) env(safe-area-inset-right) env(safe-area-inset-bottom) env(safe-area-inset-left);
}
#applehint {
position: fixed; z-index: 1; left: 50%; transform: translateX(-50%);
top: calc(env(safe-area-inset-top) + 8px); width: max-content; max-width: 90vw;
box-sizing: border-box; padding: 8px 12px;
font: 12px ui-monospace, monospace; color: #fff; text-align: center;
background: rgba(0, 0, 0, 0.85); border: 1px solid #555; border-radius: 3px;
}
</style>
<script>
(() => {
if (navigator.standalone !== false || document.fullscreenEnabled) return;
const KEY = "apple-hint-dismissed";
try { if (localStorage.getItem(KEY)) return; } catch {}
const hint = document.createElement("div");
hint.id = "applehint";
hint.textContent = "For full screen: tap Share, then Add to Home Screen. Tap to dismiss.";
hint.addEventListener("click", () => {
hint.remove();
try { localStorage.setItem(KEY, "1"); } catch {}
});
document.body.append(hint);
})();
</script>
"##;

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

fn strip_block_comments(text: &str) -> String {
    let opener = "/*";
    let closer = "*/";
    let mut out = String::new();
    let mut at = 0usize;
    loop {
        let start = match text[at..].find(opener) {
            Some(offset) => at + offset,
            None => {
                out.push_str(&text[at..]);
                return out;
            }
        };
        let after_open = start + opener.len();
        let end = match text[after_open..].find(closer) {
            Some(offset) => after_open + offset,
            None => {
                out.push_str(&text[at..]);
                return out;
            }
        };
        out.push_str(&text[at..start]);
        at = end + closer.len();
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum JsState {
    Code,
    Quote(char),
    Line,
    Block,
}

fn strip_js_comments(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let end = chars.len();
    let mut out = String::new();
    let mut state = JsState::Code;
    let mut at = 0usize;
    while at < end {
        let c = chars[at];
        let pair = if at + 1 < end {
            Some((c, chars[at + 1]))
        } else {
            None
        };
        match state {
            JsState::Code => {
                if pair == Some(('/', '/')) {
                    state = JsState::Line;
                    at += 2;
                    continue;
                }
                if pair == Some(('/', '*')) {
                    state = JsState::Block;
                    at += 2;
                    continue;
                }
                if c == '\'' || c == '"' || c == '`' {
                    state = JsState::Quote(c);
                    out.push(c);
                    at += 1;
                    continue;
                }
                out.push(c);
                at += 1;
            }
            JsState::Quote(quote) => {
                if c == '\\' {
                    out.push(c);
                    if at + 1 < end {
                        out.push(chars[at + 1]);
                    }
                    at += 2;
                    continue;
                }
                if c == quote {
                    state = JsState::Code;
                }
                out.push(c);
                at += 1;
            }
            JsState::Line => {
                if c == '\n' {
                    state = JsState::Code;
                    out.push(c);
                }
                at += 1;
            }
            JsState::Block => {
                if pair == Some(('*', '/')) {
                    state = JsState::Code;
                    at += 2;
                    continue;
                }
                at += 1;
            }
        }
    }
    out
}

fn backtick_count(line: &str) -> usize {
    let chars: Vec<char> = line.chars().collect();
    let mut count = 0usize;
    for (index, &ch) in chars.iter().enumerate() {
        if ch == '`' && (index == 0 || chars[index - 1] != '\\') {
            count += 1;
        }
    }
    count
}

fn tidy(text: &str, protect_backquotes: bool) -> String {
    let mut lines: Vec<String> = Vec::new();
    let mut inside = false;
    for line in text.split('\n') {
        if inside {
            lines.push(line.to_string());
        } else {
            let stripped = line.trim();
            if !stripped.is_empty() {
                lines.push(stripped.to_string());
            }
        }
        if protect_backquotes && backtick_count(line) % 2 == 1 {
            inside = !inside;
        }
    }
    lines.join("\n")
}

fn strip_html_comments(text: &str) -> String {
    let mut out = String::new();
    let mut at = 0usize;
    loop {
        let start = match text[at..].find("<!--") {
            Some(offset) => at + offset,
            None => {
                out.push_str(&text[at..]);
                return out;
            }
        };
        out.push_str(&text[at..start]);
        let after = start + 4;
        match text[after..].find("-->") {
            Some(offset) => at = after + offset + 3,
            None => {
                out.push_str(&text[start..]);
                return out;
            }
        }
    }
}

fn ascii_word_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_' || byte >= 0x80
}

/// Find the next `<script ...>` or `<style ...>` opening tag at or after `from`.
/// Returns `(start, end_after_gt, lowercased_tag_name)`.
fn find_tag_open(text: &str, from: usize) -> Option<(usize, usize, &'static str)> {
    let bytes = text.as_bytes();
    let mut pos = from;
    while pos < bytes.len() {
        if bytes[pos] != b'<' {
            pos += 1;
            continue;
        }
        let rest = &bytes[pos + 1..];
        let kind = if rest.len() >= 6 && rest[..6].eq_ignore_ascii_case(b"script") {
            Some("script")
        } else if rest.len() >= 5 && rest[..5].eq_ignore_ascii_case(b"style") {
            Some("style")
        } else {
            None
        };
        if let Some(kind) = kind {
            let name_end = pos + 1 + kind.len();
            if name_end < bytes.len() && ascii_word_byte(bytes[name_end]) {
                pos += 1;
                continue;
            }
            if let Some(gt_offset) = text[name_end..].find('>') {
                return Some((pos, name_end + gt_offset + 1, kind));
            }
        }
        pos += 1;
    }
    None
}

fn find_close_tag(text: &str, from: usize, kind: &str) -> Option<usize> {
    let needle = format!("</{}>", kind);
    let bytes = text.as_bytes();
    let needle_bytes = needle.as_bytes();
    if needle_bytes.len() > bytes.len() {
        return None;
    }
    let mut pos = from;
    while pos + needle_bytes.len() <= bytes.len() {
        if bytes[pos..pos + needle_bytes.len()].eq_ignore_ascii_case(needle_bytes) {
            return Some(pos);
        }
        pos += 1;
    }
    None
}

fn minify(text: &str) -> Result<String, String> {
    let mut out: Vec<String> = Vec::new();
    let mut at = 0usize;
    loop {
        let opening = find_tag_open(text, at);
        let (opening_start, opening_end, kind) = match opening {
            Some(found) => found,
            None => {
                out.push(tidy(&strip_html_comments(&text[at..]), false));
                return Ok(out.join("\n"));
            }
        };
        let markup = strip_html_comments(&text[at..opening_end]);
        out.push(tidy(&markup, false));

        let closing = match find_close_tag(text, opening_end, kind) {
            Some(index) => index,
            None => return Err(format!("unclosed <{}>", kind)),
        };
        let body = &text[opening_end..closing];
        if kind == "script" {
            out.push(tidy(&strip_js_comments(body), true));
        } else {
            out.push(tidy(&strip_block_comments(body), false));
        }
        at = closing;
        let _ = opening_start;
    }
}

fn main() {
    let argv: Vec<String> = env::args().collect();
    let mut chromebook = false;
    let mut apple = false;
    let mut heartbeat: Option<String> = None;
    let mut positional: Vec<String> = Vec::new();
    for arg in &argv[1..] {
        if arg == "--chromebook" {
            chromebook = true;
        } else if arg == "--apple" {
            apple = true;
        } else if arg == "--heartbeat" {
            heartbeat = Some("web".to_string());
        } else if let Some(value) = arg.strip_prefix("--heartbeat=") {
            heartbeat = Some(value.to_string());
        } else if arg.starts_with("--heartbeat") {
            heartbeat = Some("web".to_string());
        } else {
            positional.push(arg.clone());
        }
    }
    if let Some(platform) = &heartbeat {
        if !PLATFORMS.contains(&platform.as_str()) {
            fail(&format!(
                "--heartbeat: unknown platform '{}', expected one of {}",
                platform,
                PLATFORMS.join(", ")
            ));
        }
    }
    if positional.len() != 2 {
        fail(DOC);
    }
    let source_path = &positional[0];
    let out_path = &positional[1];
    let source = fs::read_to_string(source_path)
        .unwrap_or_else(|err| fail(&format!("{}: {}", source_path, err)));
    let mut result = match minify(&source) {
        Ok(result) => format!("{}\n", result),
        Err(err) => fail(&err),
    };

    let mut head: Vec<&str> = Vec::new();
    if chromebook || apple {
        head.push(INSTALLABLE);
    }
    if chromebook {
        head.push(CHROMEBOOK);
    }
    if apple {
        head.push(APPLE_HEAD);
        result.push_str(APPLE_TAIL);
    }
    if !head.is_empty() {
        if result.matches("</title>").count() != 1 {
            fail("--chromebook and --apple need exactly one </title> to insert after");
        }
        let replacement = format!("</title>\n{}", head.join("\n"));
        result = result.replacen("</title>", &replacement, 1);
    }
    if let Some(platform) = &heartbeat {
        result.push_str(&HEARTBEAT.replace("PLATFORM", platform));
        result.push('\n');
    }
    fs::write(out_path, result.as_bytes()).unwrap_or_else(|err| fail(&format!("{}: {}", out_path, err)));
    let before = source.len();
    let after = result.len();
    let pct = if before > 0 {
        100isize - (100isize * after as isize / before as isize)
    } else {
        0
    };
    println!(
        "{}: {} -> {} bytes ({}% off)",
        out_path,
        comma_number(before),
        comma_number(after),
        pct
    );
}