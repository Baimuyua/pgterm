use crate::options::{Kind, OPTIONS};
use clap::{
    Arg, ArgAction, ArgMatches, Command,
    error::{ContextKind, ErrorKind},
};
use std::{env, path::Path};

pub const ROOT: &str = env!("CARGO_PKG_NAME");
pub const USAGE: &str = concat!(
    "Usage: ",
    env!("CARGO_PKG_NAME"),
    " [OPTIONS] [DBNAME] [USERNAME]"
);

pub fn command() -> Command {
    let mut cmd = Command::new(ROOT)
        .disable_help_flag(true)
        .disable_version_flag(true)
        .args_override_self(true);
    for &(name, short, kind, description) in OPTIONS {
        let mut option = Arg::new(name).long(name).help(description);
        if let Some(letter) = short {
            option = option.short(letter);
        }
        option = match kind {
            Kind::Flag => option.action(ArgAction::SetTrue),
            _ if matches!(name, "file" | "command") => {
                option.action(ArgAction::Append).allow_hyphen_values(true)
            }
            _ => option.allow_hyphen_values(true),
        };
        cmd = cmd.arg(option);
    }
    cmd.arg(Arg::new("database_arg"))
        .arg(Arg::new("username_arg"))
}

pub fn value<'a>(matches: &'a ArgMatches, key: &str) -> Option<&'a str> {
    matches.get_one::<String>(key).map(String::as_str)
}

pub fn values<'a>(matches: &'a ArgMatches, key: &str) -> impl Iterator<Item = &'a str> {
    matches
        .get_many::<String>(key)
        .into_iter()
        .flatten()
        .map(String::as_str)
}

fn repr(value: &str) -> String {
    let quote = if value.contains('\'') && !value.contains('"') {
        '"'
    } else {
        '\''
    };
    let mut result = quote.to_string();
    use std::fmt::Write;
    for c in value.chars() {
        match c {
            '\\' => result.push_str("\\\\"),
            '\n' => result.push_str("\\n"),
            '\t' => result.push_str("\\t"),
            '\r' => result.push_str("\\r"),
            c if c == quote => {
                result.push('\\');
                result.push(c);
            }
            c if c.is_control()
                || (c.is_whitespace() && c != ' ')
                || matches!(c, '\u{ad}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}') =>
            {
                match u32::from(c) {
                    n @ 0..=0xff => {
                        let _ = write!(result, "\\x{n:02x}");
                    }
                    n @ 0x100..=0xffff => {
                        let _ = write!(result, "\\u{n:04x}");
                    }
                    n => {
                        let _ = write!(result, "\\U{n:08x}");
                    }
                }
            }
            c => result.push(c),
        }
    }
    result.push(quote);
    result
}

pub fn usage_error(detail: &str) -> u8 {
    eprintln!("{USAGE}\nTry '{ROOT} --help' for help.\n\nError: {detail}");
    2
}

pub fn argument_error(error: clap::Error, argv: &[std::ffi::OsString]) -> u8 {
    let invalid = error
        .get(ContextKind::InvalidArg)
        .map(ToString::to_string)
        .unwrap_or_default();
    let detail = match error.kind() {
        ErrorKind::UnknownArgument | ErrorKind::TooManyValues => {
            let arg = invalid
                .strip_prefix('\'')
                .and_then(|s| s.strip_suffix('\''))
                .unwrap_or(&invalid);
            if arg.starts_with('-') && !argv.iter().any(|a| a == "--") {
                format!("No such option {}.", repr(arg))
            } else {
                format!("Got unexpected extra argument ({arg})")
            }
        }
        ErrorKind::InvalidValue | ErrorKind::WrongNumberOfValues | ErrorKind::TooFewValues
            if !invalid.is_empty() =>
        {
            let option = argv
                .last()
                .and_then(|o| o.to_str())
                .filter(|s| s.starts_with('-'))
                .or_else(|| invalid.split_whitespace().next())
                .unwrap_or("");
            eprintln!("Error: Option {} requires an argument.", repr(option));
            return 2;
        }
        _ => {
            return {
                let _ = error.print();
                2
            };
        }
    };
    usage_error(&detail)
}

pub fn integer(
    matches: &ArgMatches,
    key: &str,
    env_key: Option<&str>,
) -> Result<Option<i64>, String> {
    let raw = value(matches, key).map(str::to_owned).or_else(|| {
        env_key
            .and_then(|key| env::var(key).ok())
            .filter(|s| !s.is_empty())
    });
    raw.map(|raw| {
        raw.trim().parse().map_err(|_| {
            let option = match key {
                "port" => "'-p' / '--port'".to_owned(),
                _ => format!("'--{key}'"),
            };
            format!(
                "Invalid value for {option}: {} is not a valid integer.",
                repr(&raw)
            )
        })
    })
    .transpose()
}

pub fn validate_paths<'a>(
    files: impl Iterator<Item = &'a str>,
    config: &Path,
) -> Result<(), String> {
    for file in files {
        let path = Path::new(file);
        let failure = if !path.exists() {
            Some("does not exist")
        } else if path.is_dir() {
            Some("is a directory")
        } else if std::fs::File::open(path).is_err() {
            Some("is not readable")
        } else {
            None
        };
        if let Some(failure) = failure {
            return Err(format!(
                "Invalid value for '-f' / '--file': File {} {failure}.",
                repr(file)
            ));
        }
    }
    if config.is_dir() {
        return Err(format!(
            "Invalid value for '--pgclirc': File {} is a directory.",
            repr(&config.to_string_lossy())
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_and_repeated_commands() -> Result<(), clap::Error> {
        let m = command().try_get_matches_from([
            ROOT,
            "-h",
            "localhost",
            "-c",
            "select 1",
            "-c",
            "select 2",
        ])?;
        assert_eq!(
            m.get_one::<String>("host").map(String::as_str),
            Some("localhost")
        );
        let commands: Vec<_> = m
            .get_many::<String>("command")
            .into_iter()
            .flatten()
            .collect();
        assert_eq!(commands, ["select 1", "select 2"]);
        assert!(!m.get_flag("help"));
        Ok(())
    }
}
