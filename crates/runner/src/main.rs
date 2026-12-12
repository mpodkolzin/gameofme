//! `gameofme-run`: steps a rule file over several seeds and prints metrics as JSON.
//!
//! All of the work is in [`gameofme_runner::cli`]; this file only connects it to the
//! process: arguments in, stdout or one `error:` line on stderr out, and the exit code.

use std::ffi::OsString;
use std::io::Write as _;
use std::process::ExitCode;

use gameofme_runner::cli;

fn main() -> ExitCode {
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    match cli::execute(&args) {
        Ok(text) => {
            let mut stdout = std::io::stdout().lock();
            match stdout
                .write_all(text.as_bytes())
                .and_then(|()| stdout.flush())
            {
                Ok(()) => ExitCode::SUCCESS,
                Err(error) => {
                    eprintln!("error: cannot write to stdout: {error}");
                    ExitCode::from(cli::EXIT_FAILURE)
                }
            }
        }
        Err(error) => {
            eprintln!("error: {}", error.message);
            ExitCode::from(error.code)
        }
    }
}
