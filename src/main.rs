#![forbid(unsafe_code)]

#[cfg(unix)]
mod protected_args;

use std::process::ExitCode;

fn main() -> ExitCode {
    #[cfg(unix)]
    let args = match protected_args::read() {
        Ok(args) => args,
        Err(err) => {
            eprintln!(
                "Could not protect connection credentials ({err}). Use a service file or .pgpass."
            );
            return ExitCode::FAILURE;
        }
    };
    #[cfg(not(unix))]
    let args: Vec<_> = std::env::args_os().collect();
    pgterm::run(args)
}
