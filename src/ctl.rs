//! The client side of Agent Control: a `torch-ctl`-style CLI and MCP stdio server that talk to a
//! running game's control socket (`control_socket`). The command table and MCP tool schemas come
//! from `control_commands`; the JSON-RPC framing comes from `mcp`. The game loop still has to
//! accept the control socket and execute these commands before a real game answers.
#![cfg(not(target_arch = "wasm32"))]

use crate::control_commands::{self, Cmd};
use crate::control_socket::Stream;
use crate::mcp::Server;
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// What `torch-ctl mcp` tells an agent before its first call.
pub const INSTRUCTIONS: &str = concat!(
    "Play Torch, a Rust reimplementation of Minecraft Java Edition. Start with launch, then read the world with state, inventory, screen, entities and find_block, and act with goto, look_at_block, break, place, interact, click_slot and click_button. Actions block until they finish and report what happened. Coordinates are block coordinates; yaw 0 faces south (+Z). ",
    crate::untrusted_rule!()
);

pub fn mcp_server() -> Server<'static> {
    Server::new("torch-ctl", env!("CARGO_PKG_VERSION"), INSTRUCTIONS)
}

/// One connection to a game's control endpoint.
pub struct Client {
    writer: Stream,
    reader: BufReader<Stream>,
}

impl Client {
    pub fn connect(path: &Path, timeout: Option<Duration>) -> Result<Self, String> {
        let stream = crate::control_socket::connect(path)
            .map_err(|e| format!("cannot connect to {} ({e})", path.display()))?;
        stream
            .set_read_timeout(timeout)
            .map_err(|e| e.to_string())?;
        let reader = BufReader::new(stream.try_clone().map_err(|e| e.to_string())?);
        Ok(Self {
            writer: stream,
            reader,
        })
    }

    /// Send one command line and read its JSON reply.
    pub fn send(&mut self, line: &str) -> Result<Value, String> {
        writeln!(self.writer, "{line}").map_err(|e| e.to_string())?;
        self.writer.flush().map_err(|e| e.to_string())?;
        let mut reply = String::new();
        let n = self
            .reader
            .read_line(&mut reply)
            .map_err(|e| e.to_string())?;
        if n == 0 {
            return Err("the game closed the control connection".into());
        }
        serde_json::from_str(reply.trim_end()).map_err(|_| {
            format!(
                "the game sent a reply that is not JSON: {}",
                reply.trim_end()
            )
        })
    }
}

/// A control session: the endpoint path plus a lazily opened connection.
pub struct Session {
    pub path: PathBuf,
    pub timeout: Option<Duration>,
    client: Option<Client>,
}

impl Session {
    pub fn new(path: PathBuf) -> Self {
        let timeout = std::env::var("TORCH_CTL_TIMEOUT")
            .ok()
            .and_then(|v| v.trim().parse::<f64>().ok())
            .filter(|v| *v > 0.0)
            .map(Duration::from_secs_f64);
        Self {
            path,
            timeout,
            client: None,
        }
    }

    pub fn send_line(&mut self, line: &str) -> Result<Value, String> {
        if self.client.is_none() {
            self.client = Some(Client::connect(&self.path, self.timeout)?);
        }
        let result = self.client.as_mut().expect("connected").send(line);
        if result.is_err() {
            self.client = None;
        }
        result
    }

    /// Run the words of one command, applying a command's wire alias.
    pub fn run(&mut self, words: &[String]) -> Result<Value, String> {
        let Some(name) = words.first() else {
            return Err("no command; try `torch-ctl help`".into());
        };
        let mut words = words.to_vec();
        if let Some(cmd) = control_commands::find(name) {
            if cmd.local {
                return Err(format!(
                    "`{name}` runs in torch-ctl itself and is not implemented yet"
                ));
            }
            if let Some(wire) = cmd.wire {
                words.splice(0..1, wire.split(' ').map(str::to_owned));
            }
        }
        let line = words.join(" ");
        let reply = self.send_line(&line)?;
        if let Some(error) = reply.get("error") {
            return Err(error
                .as_str()
                .map_or_else(|| error.to_string(), str::to_owned));
        }
        Ok(reply)
    }

    fn call_tool(&mut self, name: &str, args: &Value) -> (Vec<Value>, bool) {
        let Some(cmd) = control_commands::COMMANDS
            .iter()
            .find(|c| c.mcp && control_commands::tool_name(c) == name)
        else {
            return (
                vec![text(&json!({ "error": format!("unknown tool {name}") }))],
                true,
            );
        };
        let words = match command_words(cmd, args) {
            Ok(words) => words,
            Err(e) => return (vec![text(&json!({ "error": e, "kind": "usage" }))], true),
        };
        if cmd.name == "screenshot" {
            return self.screenshot(args);
        }
        match self.run(&words) {
            Ok(reply) => {
                let text_value = text(&reply);
                let mut content = vec![text_value];
                if control_commands::UNTRUSTED.contains(&cmd.name) {
                    let mut result = json!({ "content": content });
                    crate::mcp::mark_untrusted(&mut result);
                    content = result["content"].as_array().cloned().unwrap_or_default();
                }
                (content, false)
            }
            Err(e) => (vec![text(&json!({ "error": e }))], true),
        }
    }

    fn screenshot(&mut self, args: &Value) -> (Vec<Value>, bool) {
        let mut random = [0u8; 8];
        if getrandom::fill(&mut random).is_err() {
            return (vec![text(&json!({ "error": "no random source" }))], true);
        }
        let dir = std::env::temp_dir().join(format!(
            "torch-ctl-shot-{}-{}",
            std::process::id(),
            random
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect::<String>()
        ));
        if let Err(e) = std::fs::create_dir(&dir) {
            return (vec![text(&json!({ "error": e.to_string() }))], true);
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700));
        }
        let path = dir.join("screenshot.png");
        let mut words = vec!["screenshot".to_owned(), path.display().to_string()];
        if let Some(cmd) = control_commands::find("screenshot")
            && let Some(wire) = cmd.wire
        {
            words.splice(0..1, wire.split(' ').map(str::to_owned));
        }
        let _ = args;
        let result = self.run(&words).and_then(|reply| {
            std::fs::read(&path)
                .map(|png| (reply, png))
                .map_err(|e| format!("{}: {e}", path.display()))
        });
        let _ = std::fs::remove_dir_all(&dir);
        match result {
            Ok((reply, png)) => {
                use base64::Engine;
                (
                    vec![
                        json!({ "type": "image", "data": base64::engine::general_purpose::STANDARD.encode(png), "mimeType": "image/png" }),
                        text(&reply),
                    ],
                    false,
                )
            }
            Err(e) => (vec![text(&json!({ "error": e }))], true),
        }
    }

    /// Answer the two MCP tool methods (`tools/list`, `tools/call`).
    pub fn handle_mcp(&mut self, method: &str, params: &Value) -> Result<Value, (i64, String)> {
        match method {
            "tools/list" => Ok(json!({ "tools": control_commands::tools() })),
            "tools/call" => {
                let name = params
                    .get("name")
                    .and_then(Value::as_str)
                    .ok_or((-32602, "name is required".to_string()))?;
                if !control_commands::tools().iter().any(|t| t["name"] == name) {
                    return Err((-32602, format!("Unknown tool {name}")));
                }
                let args = params.get("arguments").cloned().unwrap_or(json!({}));
                let (content, error) = self.call_tool(name, &args);
                let mut result = json!({ "content": content, "isError": error });
                let has_schema = control_commands::tools()
                    .iter()
                    .any(|t| t["name"] == name && t.get("outputSchema").is_some());
                if !error && has_schema {
                    if let Some(v) = result["content"][0]["text"]
                        .as_str()
                        .and_then(|t| serde_json::from_str::<Value>(t).ok())
                        .filter(Value::is_object)
                    {
                        result["structuredContent"] = v;
                    }
                }
                Ok(result)
            }
            other => Err((-32601, format!("unknown method {other}"))),
        }
    }

    pub fn serve_mcp(&mut self) -> Result<(), String> {
        mcp_server().serve(|method, params| self.handle_mcp(method, params))
    }
}

fn text(v: &Value) -> Value {
    json!({ "type": "text", "text": serde_json::to_string_pretty(v).unwrap_or_default() })
}

/// Turn MCP tool arguments into CLI words (schema validation and `--flag` handling live in
/// `control_commands::line_for`).
fn command_words(cmd: &Cmd, args: &Value) -> Result<Vec<String>, String> {
    control_commands::line_for(cmd, args)
}

/// The text `torch-ctl help` prints.
pub fn help_overview() -> String {
    let mut out = format!(
        "torch-ctl {}\n\n{}",
        env!("CARGO_PKG_VERSION"),
        control_commands::overview()
    );
    out.push_str("\n\nCommands:\n");
    for group in control_commands::Group::ALL {
        let first = control_commands::COMMANDS
            .iter()
            .find(|c| c.group == group)
            .map(|c| c.usage)
            .unwrap_or("");
        out.push_str(&format!("  {:<28} {}\n", group.title(), first));
    }
    out
}

/// Run the CLI with `args` (without program name). Returns the process exit code.
pub fn run_cli(args: &[String]) -> u8 {
    if args.is_empty() || args[0] == "help" || args[0] == "--help" || args[0] == "-h" {
        if args.iter().any(|a| a == "--markdown") {
            print!("{}", control_commands::markdown());
        } else if let Some(name) = args.get(1).filter(|a| !a.starts_with('-')) {
            match control_commands::find(name) {
                Some(cmd) => print!("{}", control_commands::detail(cmd)),
                None => {
                    eprintln!("unknown command `{name}`; try `torch-ctl help`");
                    return 2;
                }
            }
        } else {
            print!("{}", help_overview());
        }
        return 0;
    }
    if args[0] == "mcp" {
        let mut session = Session::new(crate::control_socket::default_path());
        return match session.serve_mcp() {
            Ok(()) => 0,
            Err(e) => {
                eprintln!("{e}");
                1
            }
        };
    }
    let mut words = args.to_vec();
    if let Some(cmd) = control_commands::find(&words[0]) {
        if words.iter().any(|w| w == "--help" || w == "-h") {
            print!("{}", control_commands::detail(cmd));
            return 0;
        }
        if cmd.local {
            eprintln!(
                "`{}` runs in torch-ctl itself and is not implemented yet",
                cmd.name
            );
            return 2;
        }
    }
    if words.first().is_some_and(|w| w == "help") {
        print!("{}", control_commands::overview());
        return 0;
    }
    let mut session = Session::new(crate::control_socket::default_path());
    match session.run(&words) {
        Ok(reply) => {
            println!(
                "{}",
                serde_json::to_string_pretty(&reply).unwrap_or_default()
            );
            0
        }
        Err(e) => {
            eprintln!("{e}");
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn mcp_tools_list_and_call_reach_the_control_socket() {
        let dir = std::env::temp_dir().join(format!("torch-ctl-test-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("control.sock");
        let _ = std::fs::remove_file(&path);
        let server = crate::control_socket::Server::start(&path).unwrap();
        let caller_path = path.clone();
        let caller = std::thread::spawn(move || {
            let mut s = Session::new(caller_path);
            let list = s.handle_mcp("tools/list", &json!({})).expect("tools/list");
            let call = s
                .handle_mcp("tools/call", &json!({ "name": "state", "arguments": {} }))
                .expect("tools/call");
            (list, call)
        });
        let mut handled = 0;
        while handled < 1 {
            if let Some(req) = server.try_recv() {
                let reply = if req.line == "state" {
                    json!({ "health": 20, "pos": [1, 2, 3] })
                } else {
                    json!({ "error": format!("unknown command {}", req.line) })
                };
                let _ = req.reply.send(reply.to_string());
                handled += 1;
            } else {
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        let (list, call) = caller.join().unwrap();
        assert!(
            list["tools"]
                .as_array()
                .unwrap()
                .iter()
                .any(|t| t["name"] == "state")
        );
        assert_eq!(call["isError"], false);
        let reply: Value =
            serde_json::from_str(call["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(reply["health"], 20);
        drop(server);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn help_lists_commands_and_markdown() {
        let text = help_overview();
        assert!(text.contains("torch-ctl"));
        let md = control_commands::markdown();
        assert!(md.contains("torch-ctl"));
    }
}
