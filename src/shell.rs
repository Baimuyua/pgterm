//! Bash calls the binary directly. Option names and service files never need
//! a database. The two catalog lookups use a short timeout and never prompt.
use crate::{config, options::OPTIONS};
use pgterm_connection::Options;
use std::{env, ffi::OsString, fs};

pub fn handle(args: &[OsString]) -> bool {
    match args {
        [_, flag, shell] if flag == "--completions" && shell == "bash" => {
            print!("{}", include_str!("../pgterm-completion.bash"));
        }
        [_, flag, prev, cur] if flag == "--_complete" => {
            let prev = prev.to_string_lossy();
            let prefix = cur.to_string_lossy();
            for value in candidates(&prev, &prefix) {
                if value.starts_with(prefix.as_ref()) && !value.chars().any(char::is_control) {
                    println!("{value}");
                }
            }
        }
        _ => return false,
    }
    true
}
fn candidates(prev: &str, prefix: &str) -> Vec<String> {
    if prefix.starts_with('-') {
        return OPTIONS
            .iter()
            .map(|(name, _, _, _)| format!("--{name}"))
            .chain(["--completions".into()])
            .collect();
    }
    if prefix.starts_with("service=") {
        let path = env::var_os("PGSERVICEFILE")
            .map(Into::into)
            .unwrap_or_else(|| config::home().join(".pg_service.conf"));
        return fs::read_to_string(path)
            .unwrap_or_default()
            .lines()
            .filter_map(|line| {
                line.trim()
                    .strip_prefix('[')?
                    .strip_suffix(']')
                    .map(|name| format!("service={name}"))
            })
            .collect();
    }
    let query = match prev {
        "-h" | "--host" => {
            let text =
                fs::read_to_string(config::home().join(".ssh/known_hosts")).unwrap_or_default();
            let mut names: Vec<_> = text
                .lines()
                .filter_map(|s| s.split_whitespace().next())
                .filter(|s| !s.starts_with(['|', '#', '@']))
                .flat_map(|s| s.split(','))
                .map(|s| {
                    s.strip_prefix('[')
                        .and_then(|s| s.split_once("]:"))
                        .map_or(s, |p| p.0)
                        .to_owned()
                })
                .collect();
            names.sort_unstable();
            names.dedup();
            return names;
        }
        "-D" | "--dsn" => {
            return config::Config::read(&config::filename(None))
                .ok()
                .map(|c| {
                    c.section("alias_dsn")
                        .iter()
                        .map(|(name, _)| name.clone())
                        .collect()
                })
                .unwrap_or_default();
        }
        "-U" | "-u" | "--user" | "--username" => {
            "SELECT usename FROM pg_catalog.pg_user ORDER BY 1"
        }
        "-p" | "--port" | "--row-limit" | "--help" | "-v" | "--version" | "-c" | "--command"
        | "--timeout" => return vec![],
        _ => "SELECT datname FROM pg_catalog.pg_database ORDER BY 1",
    };
    let options = Options {
        database: Some("postgres".into()),
        never_password: true,
        timeout: Some(2),
        ..Default::default()
    };
    let Ok(mut conn) = options.connect() else {
        return vec![];
    };
    conn.client
        .query(query, &[])
        .unwrap_or_default()
        .into_iter()
        .filter_map(|row| row.try_get(0).ok())
        .collect()
}
