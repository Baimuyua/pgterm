//! Parse arguments and run a CLI session after startup credential handling.
use crate::{cli, config, help, session, shell};
use std::{ffi::OsString, process::ExitCode};

pub fn run(args: Vec<OsString>) -> ExitCode {
    if shell::handle(&args) {
        return ExitCode::SUCCESS;
    }
    let matches = match cli::command().try_get_matches_from(&args) {
        Ok(matches) => matches,
        Err(error) => return ExitCode::from(cli::argument_error(error, &args)),
    };
    if matches.get_flag("help") {
        print!("{}", help::render());
        return ExitCode::SUCCESS;
    }
    let config = config::filename(cli::value(&matches, "pgclirc"));
    let parse = || -> Result<_, String> {
        let port = cli::integer(&matches, "port", Some("PGPORT"))?;
        let timeout = cli::integer(&matches, "timeout", None)?;
        let row_limit = cli::integer(&matches, "row-limit", Some("PGROWLIMIT"))?;
        cli::validate_paths(cli::values(&matches, "file"), &config)?;
        Ok((port, timeout, row_limit))
    };
    let (port, timeout, row_limit) = match parse() {
        Ok(options) => options,
        Err(detail) => return ExitCode::from(cli::usage_error(&detail)),
    };
    if matches.get_flag("version") {
        println!("Version: {}", env!("CARGO_PKG_VERSION"));
        return ExitCode::SUCCESS;
    }
    match session::start(matches, config, port, timeout, row_limit) {
        Ok(code) => ExitCode::from(code),
        Err(detail) => {
            if !detail.is_empty() {
                eprintln!("{detail}");
            }
            ExitCode::FAILURE
        }
    }
}
