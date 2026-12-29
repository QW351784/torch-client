//! `torch-ctl`: play and script a running Torch client through its control socket, from a shell,
//! a script or an AI agent (`torch-ctl mcp`). Ported wrapper around `torch_client::ctl` and
//! `torch_client::control_commands` (Horizon `horizon-ctl`).
#![forbid(unsafe_code)]

use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    ExitCode::from(torch_client::ctl::run_cli(&args))
}
