use std::io;
use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    // Never hold stderr across a whole export. Decoder and audio workers
    // write diagnostics from other threads while the main thread joins them.
    let mut stdout = io::stdout();
    let mut stderr = io::stderr();
    match openscreen_cli::run_cli(&args, &mut stdout, &mut stderr) {
        Ok(0) => ExitCode::SUCCESS,
        Ok(code) => ExitCode::from(code.clamp(1, 255) as u8),
        Err(err) => {
            let _ = std::io::Write::write_fmt(&mut stderr, format_args!("error: {err:#}\n"));
            ExitCode::FAILURE
        }
    }
}
