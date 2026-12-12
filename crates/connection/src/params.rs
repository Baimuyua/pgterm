//! Resolve command-line arguments and PostgreSQL connection defaults.
//! Keep passwords out of errors, debug output and process arguments.
use crate::Options;
use percent_encoding::percent_decode_str;
use std::{collections::BTreeMap, env, fs, path::PathBuf};

pub(crate) type Params = BTreeMap<String, String>;

const ENV_VARS: &[(&str, &str)] = &[
    ("PGHOST", "host"),
    ("PGHOSTADDR", "hostaddr"),
    ("PGPORT", "port"),
    ("PGUSER", "user"),
    ("PGPASSWORD", "password"),
    ("PGDATABASE", "dbname"),
    ("PGPASSFILE", "passfile"),
    ("PGAPPNAME", "application_name"),
    ("PGOPTIONS", "options"),
    ("PGCONNECT_TIMEOUT", "connect_timeout"),
    ("PGSSLMODE", "sslmode"),
    ("PGSSLCERT", "sslcert"),
    ("PGSSLKEY", "sslkey"),
    ("PGSSLROOTCERT", "sslrootcert"),
    ("PGSSLCRL", "sslcrl"),
    ("PGSSLCRLDIR", "sslcrldir"),
    ("PGSSLNEGOTIATION", "sslnegotiation"),
    ("PGSSLSNI", "sslsni"),
    ("PGSSLMINPROTOCOLVERSION", "ssl_min_protocol_version"),
    ("PGSSLMAXPROTOCOLVERSION", "ssl_max_protocol_version"),
    ("PGCHANNELBINDING", "channel_binding"),
    ("PGTARGETSESSIONATTRS", "target_session_attrs"),
    ("PGLOADBALANCEHOSTS", "load_balance_hosts"),
    ("PGGSSENCMODE", "gssencmode"),
    ("PGREQUIREAUTH", "require_auth"),
    ("PGKRBSRVNAME", "krbsrvname"),
    ("PGOAUTH_TOKEN", "oauth_token"),
    ("PGOAUTHISSUER", "oauth_issuer"),
    ("PGOAUTHCLIENTID", "oauth_client_id"),
    ("PGOAUTHCLIENTSECRET", "oauth_client_secret"),
    ("PGOAUTHSCOPE", "oauth_scope"),
    ("PGCLIENTENCODING", "client_encoding"),
];

pub(crate) fn home_file(relative: &str) -> Option<PathBuf> {
    env::var_os("HOME")
        .filter(|v| !v.is_empty())
        .map(|h| PathBuf::from(h).join(relative))
}

pub(crate) fn service_path() -> Result<PathBuf, String> {
    env::var_os("PGSERVICEFILE")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            env::var_os("PGSYSCONFDIR").map(|dir| PathBuf::from(dir).join(".pg_service.conf"))
        })
        .or_else(|| home_file(".pg_service.conf"))
        .ok_or_else(|| "Cannot locate the PostgreSQL service file".to_owned())
}

fn parse_service(input: &str, name: &str) -> Option<Params> {
    let mut found = false;
    let mut result = Params::new();
    for line in input.lines().map(str::trim) {
        if line.is_empty() || line.starts_with(['#', ';']) {
            continue;
        }
        if let Some(section) = line.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            if found {
                break;
            }
            found = section.trim() == name;
        } else if found && let Some((key, value)) = line.split_once('=') {
            let raw = value.trim();
            let unquoted = raw
                .strip_prefix('"')
                .and_then(|s| s.strip_suffix('"'))
                .or_else(|| raw.strip_prefix('\'').and_then(|s| s.strip_suffix('\'')))
                .unwrap_or(raw);
            result.insert(key.trim().to_owned(), unquoted.to_owned());
        }
    }
    found.then_some(result)
}

pub(crate) fn decode(raw: &str) -> Result<String, String> {
    for (i, _) in raw.match_indices('%') {
        if !raw
            .as_bytes()
            .get(i + 1..i + 3)
            .is_some_and(|b| b.iter().all(u8::is_ascii_hexdigit))
        {
            return Err("invalid percent-encoded token in connection URI".into());
        }
    }
    percent_decode_str(raw)
        .decode_utf8()
        .map_err(|_| "invalid UTF-8 in connection URI".to_owned())
        .and_then(|s| {
            if s.contains('\0') {
                Err("invalid NUL in connection URI".into())
            } else {
                Ok(s.into_owned())
            }
        })
}

fn parse_uri(uri: &str) -> Result<Params, String> {
    let body = uri
        .strip_prefix("postgresql://")
        .or_else(|| uri.strip_prefix("postgres://"))
        .ok_or("invalid PostgreSQL connection URI scheme")?;
    let (main, query) = body.split_once('?').unwrap_or((body, ""));
    let (authority, db) = main.split_once('/').unwrap_or((main, ""));
    let mut params = Params::new();
    if !db.is_empty() {
        params.insert("dbname".into(), decode(db)?);
    }
    let addresses = if let Some((credentials, hosts)) = authority.rsplit_once('@') {
        let (user, password) = credentials.split_once(':').unwrap_or((credentials, ""));
        if !user.is_empty() {
            params.insert("user".into(), decode(user)?);
        }
        if !password.is_empty() {
            params.insert("password".into(), decode(password)?);
        }
        hosts
    } else {
        authority
    };
    if !addresses.is_empty() {
        let mut hosts = vec![];
        let mut ports = vec![];
        for address in addresses.split(',') {
            let (host, port) = if let Some(ip) = address.strip_prefix('[') {
                let (host, tail) = ip.split_once(']').ok_or("unterminated IPv6 address")?;
                let port = if tail.is_empty() {
                    ""
                } else {
                    tail.strip_prefix(':').ok_or("invalid port")?
                };
                (host, port)
            } else {
                address.split_once(':').unwrap_or((address, ""))
            };
            hosts.push(decode(host)?);
            ports.push(decode(port)?);
        }
        if hosts.iter().any(|h| !h.is_empty()) {
            params.insert("host".into(), hosts.join(","));
        }
        if ports.iter().any(|p| !p.is_empty()) {
            params.insert("port".into(), ports.join(","));
        }
    }
    for pair in query.split('&').filter(|p| !p.is_empty()) {
        let (key, value) = pair
            .split_once('=')
            .ok_or("missing '=' in connection URI parameter")?;
        let (key, value) = (decode(key)?, decode(value)?);
        if key == "ssl" && value == "true" {
            params.insert("sslmode".into(), "require".into());
        } else {
            params.insert(key, value);
        }
    }
    Ok(params)
}

fn parse_keywords(raw: &str) -> Result<Params, String> {
    let mut params = Params::new();
    let mut tail = raw.trim_start();
    while !tail.is_empty() {
        let (key, rhs) = tail
            .split_once('=')
            .ok_or("missing '=' in connection string")?;
        let key = key.trim_end();
        if key.is_empty() || !key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
            return Err("invalid connection parameter name".into());
        }
        let mut chars = rhs.trim_start().chars();
        let quoted = chars.as_str().starts_with('\'');
        if quoted {
            chars.next();
        }
        let mut value = String::new();
        loop {
            match chars.next() {
                Some('\\') => {
                    value.push(chars.next().ok_or("trailing escape in connection string")?)
                }
                Some('\'') if quoted => {
                    if chars.as_str().starts_with(|c: char| !c.is_whitespace()) {
                        return Err("unexpected character after quoted connection value".into());
                    }
                    break;
                }
                Some(c) if !quoted && c.is_whitespace() => break,
                Some(c) => value.push(c),
                None if quoted => {
                    return Err("unterminated quoted string in connection info string".into());
                }
                None => break,
            }
        }
        params.insert(key.to_owned(), value);
        tail = chars.as_str().trim_start();
    }
    Ok(params)
}

pub(crate) fn resolve(options: &Options) -> Result<(Params, Option<String>), String> {
    let get = |k: &str| env::var(k).ok().filter(|s| !s.is_empty());
    let mut params: Params = ENV_VARS
        .iter()
        .filter_map(|(e, k)| get(e).map(|v| (k.to_string(), v)))
        .collect();
    let raw = options
        .database
        .as_deref()
        .filter(|s| !s.is_empty())
        .or_else(|| params.get("dbname").map(String::as_str))
        .unwrap_or("");
    let mut explicit = if raw.starts_with("postgres://") || raw.starts_with("postgresql://") {
        parse_uri(raw)?
    } else if raw.contains('=') {
        parse_keywords(raw)?
    } else if raw.contains("://") {
        return Err("invalid PostgreSQL connection URI scheme".into());
    } else {
        Params::new()
    };
    let is_dsn = !explicit.is_empty() || raw.contains("://");
    let service = explicit.remove("service").or_else(|| get("PGSERVICE"));
    if !is_dsn && service.is_none() && !raw.is_empty() {
        explicit.insert("dbname".into(), raw.to_owned());
    }
    // PGDATABASE may itself contain the full connection string (including
    // credentials). Never reuse that string as a database name.
    if is_dsn
        && (options.listing
            || params
                .get("dbname")
                .is_some_and(|s| s.contains("://") || s.contains('=')))
    {
        params.remove("dbname");
    }
    if let Some(name) = &service {
        let file = service_path()?;
        let content = match fs::read_to_string(&file) {
            Ok(contents) => contents,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(e) => return Err(format!("{}: {e}", file.display())),
        };
        params.extend(
            parse_service(&content, name)
                .ok_or_else(|| format!("service '{name}' was not found in {}", file.display()))?,
        );
    }
    if service.is_some()
        && let Some(user) = get("PGUSER")
    {
        params.insert("user".into(), user);
    }
    if options.force_password {
        params.remove("password");
    }
    for (key, value) in [
        ("host", &options.host),
        ("user", &options.user),
        ("application_name", &options.application_name),
        ("password", &options.password),
    ] {
        if let Some(value) = value.as_deref().filter(|v| !v.is_empty()) {
            params.insert(key.to_owned(), value.to_owned());
        }
    }
    if let Some(port) = options.port {
        params.insert("port".into(), port.to_string());
    }
    params.extend(explicit);
    if let Some(seconds) = options.timeout {
        params.insert("connect_timeout".into(), seconds.to_string());
    }
    params
        .entry("connect_timeout".into())
        .or_insert_with(|| options.default_timeout.to_string());
    let username = if let Some(user) = params.get("user").filter(|u| !u.is_empty()) {
        user.clone()
    } else {
        get("LOGNAME")
            .or_else(|| get("USER"))
            .or_else(|| whoami::username().ok())
            .ok_or("cannot determine user name")?
    };
    params.insert("user".into(), username.clone());
    if params.get("dbname").is_none_or(String::is_empty) {
        params.insert(
            "dbname".into(),
            if options.listing {
                "postgres".into()
            } else {
                username
            },
        );
    }
    params
        .entry("application_name".into())
        .or_insert_with(|| "pgterm".into());
    Ok((params, service))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn keywords_preserve_quotes_and_backslashes() {
        let p = parse_keywords(
            r"  host = localhost password='a b\'c\\d' options=foo\ bar user=one user=two",
        )
        .unwrap();
        assert_eq!(p["password"], "a b'c\\d");
        assert_eq!(p["user"], "two");
        assert_eq!(p["options"], "foo bar");
        assert!(
            parse_keywords("password='secret")
                .unwrap_err()
                .find("secret")
                .is_none()
        );
    }
    #[test]
    fn uri_and_multihost() {
        let p = parse_uri(
            "postgresql://us%40er:p%3Aa+ss@[::1]:6000,db/库?options=a%20b&sslmode=verify-full",
        )
        .unwrap();
        assert_eq!(p["host"], "::1,db");
        assert_eq!(p["port"], "6000,");
        assert_eq!(p["user"], "us@er");
        assert_eq!(p["password"], "p:a+ss");
        assert_eq!(p["dbname"], "库");
        assert_eq!(p["options"], "a b");
        assert_eq!(parse_uri("postgres://%2Ftmp/mydb").unwrap()["host"], "/tmp");
        assert!(parse_uri("postgres://x?password=%00").is_err());
        assert!(parse_uri("postgres://x?password=%ab%a").is_err());
    }
    #[test]
    fn exact_service_and_assignment_names() {
        let input = "# comment\n[a]\nuser=b\n[aa]\n user = 'u'\npassword=1=2\n[b]\nuser=x";
        let p = parse_service(input, "aa").unwrap();
        assert_eq!(p["user"], "u");
        assert_eq!(p["password"], "1=2");
        assert!(parse_service(input, "missing").is_none());
    }
}
