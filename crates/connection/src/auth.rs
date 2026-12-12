//! Password prompts and credential sources. Never send a password to a subprocess.
use crate::params::{Params, home_file};
use std::{
    fs::File,
    io::{self, BufRead, IsTerminal},
};

fn parse_line(line: &str) -> Option<[String; 5]> {
    if line.starts_with('#') {
        return None;
    }
    let mut values = std::array::from_fn(|_| String::new());
    let mut index = 0;
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        match c {
            ':' if index < 4 => index += 1,
            '\\' => values[index].push(chars.next()?),
            _ => values[index].push(c),
        }
    }
    (index == 4).then_some(values)
}

fn lookup(file: File, fields: [&str; 4]) -> Option<String> {
    let meta = file.metadata().ok()?;
    if !meta.is_file() {
        return None;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if meta.mode() & 0o077 != 0 {
            return None;
        }
    }
    for line in io::BufReader::new(file).lines() {
        let Some(row) = parse_line(&line.ok()?) else {
            continue;
        };
        if row
            .iter()
            .zip(fields)
            .all(|(pattern, field)| pattern == "*" || pattern == field)
        {
            return row.into_iter().last();
        }
    }
    None
}

pub(crate) fn passfile(params: &Params, host: &str, port: u16) -> Option<String> {
    let path = params
        .get("passfile")
        .map(Into::into)
        .or_else(|| home_file(".pgpass"))?;
    let host = if host == crate::socket_dir() || host.is_empty() {
        "localhost"
    } else {
        host
    };
    lookup(
        File::open(path).ok()?,
        [host, &port.to_string(), &params["dbname"], &params["user"]],
    )
}

pub(crate) fn prompt(user: &str) -> Result<String, String> {
    if !io::stdin().is_terminal() {
        return Err("no password supplied".into());
    }
    rpassword::prompt_password(format!("Password for {user}: ")).map_err(|e| e.to_string())
}

/// Read the explicit key first. Older pgcli used an empty final component
/// for a URI with no port. Never try that fallback on a non-default port.
pub(crate) fn stored_password(
    key: &str,
    implicit_default_port: bool,
    mut read: impl FnMut(&str) -> Option<String>,
) -> Option<String> {
    read(key).or_else(|| {
        if implicit_default_port {
            read(key.strip_suffix("5432")?)
        } else {
            None
        }
    })
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(crate) fn keyring_get(key: &str) -> Option<String> {
    keyring::Entry::new("pgcli", key)
        .ok()?
        .get_password()
        .ok()
        .filter(|v| !v.is_empty())
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(crate) fn keyring_set(key: &str, password: &str) {
    if let Err(e) = keyring::Entry::new("pgcli", key).and_then(|entry| entry.set_password(password))
    {
        eprintln!("Set password in keyring returned: {e}");
    }
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
pub(crate) fn keyring_get(_: &str) -> Option<String> {
    None
}
#[cfg(not(any(target_os = "linux", target_os = "macos")))]
pub(crate) fn keyring_set(_: &str, _: &str) {}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn prefer_current_keys_and_restrict_legacy_fallback() {
        let legacy = |s: &str| (s == "me@db@").then(|| String::from("old"));
        assert_eq!(
            stored_password("me@db@5432", true, legacy).as_deref(),
            Some("old")
        );
        assert_eq!(stored_password("me@db@5432", false, legacy), None);
        assert_eq!(stored_password("me@db@6000", true, legacy), None);
        assert_eq!(
            stored_password("me@db@5432", true, |s| Some(s.to_owned())).as_deref(),
            Some("me@db@5432")
        );
    }

    #[test]
    fn escaped_delimiters_and_comments() {
        assert!(parse_line("#host:*:*:*:pass").is_none());
        assert!(parse_line("too:few:fields").is_none());
        assert_eq!(
            parse_line(r"\:\:1:5432:db:user:p\:a\\ss").unwrap(),
            ["::1", "5432", "db", "user", "p:a\\ss"]
        );
    }

    #[cfg(unix)]
    #[test]
    fn passfile_checks_permissions_and_first_matching_row() -> io::Result<()> {
        use std::io::Write;
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        let path = std::env::temp_dir().join(format!(
            "pgcli-connection-{}-pgpass-test",
            std::process::id()
        ));
        let mut f = File::options()
            .create_new(true)
            .write(true)
            .mode(0o600)
            .open(&path)?;
        writeln!(f, "a:*:*:*:ignore\nb:5432:*:user:first\n*:*:*:*:second")?;
        let fields = ["b", "5432", "db", "user"];
        assert_eq!(lookup(File::open(&path)?, fields).as_deref(), Some("first"));
        f.set_permissions(std::fs::Permissions::from_mode(0o644))?;
        assert_eq!(lookup(File::open(&path)?, fields), None);
        std::fs::remove_file(path)
    }
}
