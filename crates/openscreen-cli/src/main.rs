use std::io;
use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let stdout = io::stdout();
    let stderr = io::stderr();
    let mut out_lock = stdout.lock();
    let mut err_lock = stderr.lock();

    match openscreen_cli::run_cli(&args, &mut out_lock, &mut err_lock) {
        Ok(0) => ExitCode::SUCCESS,
        Ok(code) => ExitCode::from(code.clamp(1, 255) as u8),
        Err(err) => {
            let _ = std::io::Write::write_fmt(&mut err_lock, format_args!("error: {err:#}\n"));
            ExitCode::FAILURE
        }
    }
}
