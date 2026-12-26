//! `gameofme-evolve`: evolves rule sets, and keeps each run in a directory.
//!
//! All of the work is in [`gameofme_runner::evolution::cli`]; this file only connects it to the
//! process: arguments in, stdout, progress and errors on stderr, and the exit code.

use std::ffi::OsString;
use std::io::Write as _;
use std::process::ExitCode;

use gameofme_runner::cli::EXIT_FAILURE;
use gameofme_runner::evolution::cli;

fn main() -> ExitCode {
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    match cli::execute(&args, &mut std::io::stderr()) {
        Ok(finished) => {
            let mut stdout = std::io::stdout().lock();
            match stdout
                .write_all(finished.stdout.as_bytes())
                .and_then(|()| stdout.flush())
            {
                Ok(()) => ExitCode::from(finished.code),
                Err(error) => {
                    // Not `eprintln`, which panics when stderr is closed too.
                    let _ = writeln!(std::io::stderr(), "error: cannot write to stdout: {error}");
                    ExitCode::from(EXIT_FAILURE)
                }
            }
        }
        Err(error) => {
            let _ = writeln!(std::io::stderr(), "error: {}", error.message);
            ExitCode::from(error.code)
        }
    }
}
