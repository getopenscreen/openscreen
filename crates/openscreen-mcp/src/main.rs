//! Standalone native MCP server binary (`openscreen-mcp`).
//!
//! Usage:
//! - `openscreen-mcp [--projects-dir <dir>] [--allow-edits]` (stdio JSON-RPC 2.0)
//! - `openscreen-mcp [--projects-dir <dir>] --http <port> [--token <token>] [--allow-edits]`

use std::io::{self, Write};
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;

use anyhow::{bail, Result};
use openscreen_core::store::ProjectStore;
use openscreen_mcp::http::McpHttpServer;
use openscreen_mcp::McpServer;

fn default_projects_dir() -> PathBuf {
    if let Ok(dir) = std::env::var("OPENSCREEN_PROJECTS_DIR") {
        if !dir.trim().is_empty() {
            return PathBuf::from(dir);
        }
    }
    std::env::current_dir()
        .unwrap_or_else(|_| PathBuf::from("."))
        .join("openscreen-projects")
}

fn run_mcp() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut projects_dir = default_projects_dir();
    let mut http_port: Option<u16> = None;
    let mut token: Option<String> = None;
    let mut allow_edits = false;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "-h" | "--help" => {
                println!(
                    "openscreen-mcp {}\n\nUSAGE:\n  openscreen-mcp [--projects-dir <dir>] [--http <port>] [--token <token>] [--allow-edits]",
                    env!("CARGO_PKG_VERSION")
                );
                return Ok(());
            }
            "--projects-dir" => {
                i += 1;
                let Some(val) = args.get(i) else {
                    bail!("missing value after `--projects-dir`");
                };
                projects_dir = PathBuf::from(val);
            }
            "--http" => {
                i += 1;
                let Some(val) = args.get(i) else {
                    bail!("missing value after `--http`");
                };
                http_port = Some(val.parse()?);
            }
            "--token" => {
                i += 1;
                let Some(val) = args.get(i) else {
                    bail!("missing value after `--token`");
                };
                token = Some(val.clone());
            }
            "--allow-edits" => allow_edits = true,
            other => bail!("unknown flag `{other}`"),
        }
        i += 1;
    }

    let server = Arc::new(McpServer::new(ProjectStore::new(&projects_dir), allow_edits));
    if let Some(port) = http_port {
        let auth_token = token.unwrap_or_else(|| "openscreen-dev-token".to_string());
        let http = McpHttpServer::bind(port, auth_token, server)?;
        writeln!(
            io::stderr(),
            "openscreen-mcp HTTP listening on http://{} (projects={}, allowEdits={})",
            http.local_addr(),
            projects_dir.display(),
            allow_edits
        )?;
        http.run()?;
    } else {
        server.serve_stdio()?;
    }
    Ok(())
}

fn main() -> ExitCode {
    match run_mcp() {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("openscreen-mcp error: {err:#}");
            ExitCode::FAILURE
        }
    }
}
