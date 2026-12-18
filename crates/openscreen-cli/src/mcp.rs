//! Standalone MCP server, identical to the CLI's "mcp" subcommand.
use std::io;
use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<_> = std::env::args().skip(1).collect();
    match openscreen_cli::cmd_mcp(&args, &mut io::stderr()) {
        Ok(_) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("openscreen-mcp error: {err:#}");
            ExitCode::FAILURE
        }
    }
}
