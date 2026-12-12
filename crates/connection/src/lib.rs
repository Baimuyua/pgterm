//! PostgreSQL connection settings, authentication and transport for pgterm.
#![forbid(unsafe_code)]

mod auth;
mod oauth;
mod params;
mod ssh;
mod tls;

use params::Params;
use postgres::{Client, Config, NoTls, config::SslMode};
use std::{
    error::Error,
    io::IsTerminal,
    net::IpAddr,
    sync::{Arc, Mutex},
};
use tokio_postgres_rustls::MakeRustlsConnect;

/// Parsed CLI options. The database may be a plain name, URI or conninfo string.
/// Deliberately does not implement Debug, since several fields can hold secrets.
#[derive(Clone)]
pub struct Options {
    pub host: Option<String>,
    pub database: Option<String>,
    pub user: Option<String>,
    pub password: Option<String>,
    pub port: Option<u16>,
    pub application_name: Option<String>,
    pub timeout: Option<u64>,
    pub default_timeout: u64,
    pub listing: bool,
    pub force_password: bool,
    pub never_password: bool,
    pub keyring: bool,
    pub dsn_alias: Option<String>,
    pub ssh_tunnel: Option<String>,
    pub dsn_ssh_tunnels: Vec<(String, String)>,
    pub ssh_tunnels: Vec<(String, String)>,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            host: None,
            database: None,
            user: None,
            password: None,
            port: None,
            application_name: None,
            timeout: None,
            default_timeout: 30,
            listing: false,
            force_password: false,
            never_password: false,
            keyring: false,
            dsn_alias: None,
            ssh_tunnel: None,
            dsn_ssh_tunnels: vec![],
            ssh_tunnels: vec![],
        }
    }
}

type Notices = Arc<Mutex<Vec<String>>>;

/// Keep the transport alive until after the PostgreSQL client disconnects.
pub struct Connection {
    pub client: Client,
    pub host: String,
    pub port: u16,
    pub user: String,
    pub database: String,
    pub service: Option<String>,
    config: Config,
    connector: Option<MakeRustlsConnect>,
    notices: Notices,
    tunnel: Option<Arc<ssh::Tunnel>>,
}

#[derive(Clone)]
pub struct CancelToken {
    token: postgres::CancelToken,
    connector: Option<MakeRustlsConnect>,
}

impl CancelToken {
    pub fn cancel(&self) -> Result<(), String> {
        match self.connector.clone() {
            Some(tls) => self.token.cancel_query(tls),
            None => self.token.cancel_query(NoTls),
        }
        .map_err(|e| describe(&e))
    }
}

impl Connection {
    pub fn cancel_token(&self) -> CancelToken {
        CancelToken {
            token: self.client.cancel_token(),
            connector: self.connector.clone(),
        }
    }
    pub fn cancel(&self) -> Result<(), String> {
        self.cancel_token().cancel()
    }
    pub fn notices(&self) -> Vec<String> {
        std::mem::take(&mut *self.notices.lock().unwrap_or_else(|e| e.into_inner()))
    }
    /// Open a separate authenticated connection, without re-prompting for credentials.
    pub fn reconnect(&self) -> Result<Self, String> {
        self.switch_database(&self.database)
    }

    /// Change only the database. Keep the resolved endpoint, transport policy,
    /// credentials and the live tunnel, even for connections opened via a service.
    pub fn switch_database(&self, database: &str) -> Result<Self, String> {
        self.opener(database)()
    }

    /// Capture connection settings without blocking the editor on network I/O.
    pub fn opener(
        &self,
        database: &str,
    ) -> impl FnOnce() -> Result<Self, String> + Send + 'static + use<> {
        let mut config = self.config.clone();
        let connector = self.connector.clone();
        let (host, port, user) = (self.host.clone(), self.port, self.user.clone());
        let database = database.to_owned();
        let service = self.service.clone();
        let tunnel = self.tunnel.clone();
        move || {
            config.dbname(&database);
            let notices = capture_notices(&mut config);
            let client = open(&config, connector.clone()).map_err(|e| describe(&e))?;
            Ok(Self {
                client,
                config,
                notices,
                connector,
                host,
                port,
                user,
                database,
                service,
                tunnel,
            })
        }
    }
}

fn capture_notices(config: &mut Config) -> Notices {
    let notices = Notices::default();
    let sink = notices.clone();
    config.notice_callback(move |n| {
        let mut messages = sink.lock().unwrap_or_else(|e| e.into_inner());
        messages.push(n.message().to_owned());
        if let Some(detail) = n.detail() {
            messages.push(detail.to_owned());
        }
    });
    notices
}

fn open(config: &Config, connector: Option<MakeRustlsConnect>) -> Result<Client, postgres::Error> {
    match connector {
        Some(tls) => config.connect(tls),
        None => config.connect(NoTls),
    }
}

fn describe(error: &postgres::Error) -> String {
    if let Some(e) = error.as_db_error() {
        return format!("{}:  {}", e.severity(), e.message());
    }
    let mut e: &dyn Error = error;
    while let Some(cause) = e.source() {
        e = cause;
    }
    if e.to_string() == "password missing" {
        "no password supplied".into()
    } else {
        e.to_string()
    }
}

fn socket_dir() -> &'static str {
    if cfg!(target_os = "linux") && std::path::Path::new("/var/run/postgresql").is_dir() {
        "/var/run/postgresql"
    } else {
        "/tmp"
    }
}

#[derive(Clone)]
struct Endpoint {
    host: String,
    addr: Option<IpAddr>,
    port: u16,
}

fn endpoints(params: &Params) -> Result<Vec<Endpoint>, String> {
    let values = |key: &str| {
        params
            .get(key)
            .map(|s| s.split(',').collect::<Vec<_>>())
            .unwrap_or_default()
    };
    let hosts = values("host");
    let addrs = values("hostaddr");
    let ports = values("port");
    let count = hosts.len().max(addrs.len()).max(1);
    if (!hosts.is_empty() && hosts.len() != count)
        || (!addrs.is_empty() && addrs.len() != count)
        || (ports.len() > 1 && ports.len() != count)
    {
        return Err("invalid number of hosts, host addresses or ports".into());
    }
    let mut out = Vec::with_capacity(count);
    for i in 0..count {
        let addr = addrs
            .get(i)
            .filter(|s| !s.is_empty())
            .map(|v| v.parse().map_err(|_| "invalid hostaddr"))
            .transpose()?;
        let host = hosts
            .get(i)
            .copied()
            .filter(|s| !s.is_empty())
            .or_else(|| addrs.get(i).copied().filter(|s| !s.is_empty()))
            .unwrap_or_else(|| socket_dir())
            .to_owned();
        let port = ports
            .get(i)
            .or_else(|| ports.first())
            .copied()
            .filter(|s| !s.is_empty())
            .unwrap_or("5432")
            .parse::<u16>()
            .ok()
            .filter(|&p| p != 0)
            .ok_or("invalid port number")?;
        out.push(Endpoint { host, addr, port });
    }
    Ok(out)
}

fn driver_config(params: &Params) -> Result<Config, String> {
    let mut dsn = String::new();
    for (key, value) in params {
        match key.as_str() {
            "host"
            | "hostaddr"
            | "port"
            | "password"
            | "passfile"
            | "sslmode"
            | "sslcert"
            | "sslrootcert"
            | "sslkey"
            | "sslcrl"
            | "sslcrldir"
            | "oauth_issuer"
            | "oauth_client_id"
            | "oauth_client_secret"
            | "oauth_scope"
            | "sslpassword"
            | "sslsni"
            | "ssl_min_protocol_version"
            | "ssl_max_protocol_version" => continue,
            "client_encoding"
                if matches!(value.to_ascii_lowercase().as_str(), "utf8" | "utf-8") =>
            {
                continue;
            }
            "gssencmode" if matches!(value.as_str(), "disable" | "prefer") => continue,
            "gssencmode" if value == "require" => {
                return Err("GSS transport encryption is unavailable".into());
            }
            "krbsrvname" | "require_auth" | "oauth_token" => {}
            "user"
            | "dbname"
            | "application_name"
            | "options"
            | "connect_timeout"
            | "tcp_user_timeout"
            | "sslnegotiation"
            | "target_session_attrs"
            | "channel_binding"
            | "keepalives"
            | "keepalives_idle"
            | "keepalives_interval"
            | "keepalives_retries"
            | "load_balance_hosts" => {}
            _ if !key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') => {
                return Err("invalid connection parameter name".into());
            }
            _ => {
                return Err(format!(
                    "unsupported PostgreSQL connection parameter: {key}"
                ));
            }
        }
        dsn.push_str(key);
        dsn.push_str("='");
        dsn.push_str(&value.replace('\\', "\\\\").replace('\'', "\\'"));
        dsn.push_str("' ");
    }
    if params.contains_key("oauth_issuer") && !params.contains_key("oauth_token") {
        dsn.push_str("oauth_discovery=1 ");
    }
    dsn.parse()
        .map_err(|_| "invalid PostgreSQL connection parameters".into())
}

impl Options {
    pub fn connect(&self) -> Result<Connection, String> {
        let (params, service) = params::resolve(self)?;
        self.connect_resolved(params, service)
    }

    /// An explicit identity or server change must not forward a prior login's
    /// password or bearer token to the new endpoint.
    pub fn connect_as(
        &self,
        database: &str,
        user: &str,
        host: &str,
        port: u16,
        old: &Connection,
    ) -> Result<Connection, String> {
        let (mut params, service) = params::resolve(self)?;
        params.remove("password");
        params.remove("oauth_token");
        if host != old.host {
            params.remove("hostaddr");
        }
        params.insert("host".into(), host.into());
        params.insert("port".into(), port.to_string());
        params.insert("dbname".into(), database.into());
        params.insert("user".into(), user.into());
        self.connect_resolved(params, service)
    }

    fn connect_resolved(
        &self,
        params: Params,
        service: Option<String>,
    ) -> Result<Connection, String> {
        let mut params = params;
        let oauth = oauth::prepare(&mut params)?;
        let base = driver_config(&params)?;
        let mut errors = vec![];
        let mut endpoints = endpoints(&params)?;
        if params
            .get("load_balance_hosts")
            .is_some_and(|s| s == "random")
        {
            use rand::seq::SliceRandom;
            endpoints.shuffle(&mut rand::rng());
        }
        for endpoint in endpoints {
            let Endpoint { host, addr, port } = endpoint;
            let socket = host.starts_with('/');
            let mut config = base.clone();
            let policy = tls::mode(&params, socket)?;
            let mode = policy.initial();
            let mut connector = if mode == SslMode::Disable {
                None
            } else {
                Some(tls::connector(&params, policy, !self.never_password)?)
            };
            config.host(&host).ssl_mode(mode);
            let tunnel = if let Some(url) = ssh::select(self, &host)? {
                if socket {
                    return Err("SSH forwarding needs a TCP database host".into());
                }
                let timeout = config.get_connect_timeout().copied();
                let tunnel = Arc::new(ssh::Tunnel::start(
                    &url,
                    &host,
                    port,
                    timeout,
                    !self.never_password,
                )?);
                config
                    .hostaddr(IpAddr::from([127, 0, 0, 1]))
                    .port(tunnel.port);
                Some(tunnel)
            } else {
                config.port(port);
                if let Some(addr) = addr {
                    config.hostaddr(addr);
                }
                None
            };
            let user = params["user"].clone();
            let key = format!("{user}@{host}@{port}");
            let mut password = params
                .get("password")
                .filter(|_| !oauth)
                .filter(|s| !s.is_empty())
                .cloned();
            if !oauth && password.is_none() && self.force_password {
                password = Some(auth::prompt(&user)?);
            }
            if !oauth && password.is_none() && self.keyring {
                password =
                    auth::stored_password(&key, !params.contains_key("port"), auth::keyring_get);
            }
            let secret = password.clone().or_else(|| {
                if oauth {
                    None
                } else {
                    auth::passfile(&params, &host, port)
                }
            });
            if let Some(pw) = secret {
                config.password(pw);
            }
            let notices = capture_notices(&mut config);
            let mut result = open(&config, connector.clone());
            if let Err(error) = &result
                && oauth
                && !params.contains_key("oauth_token")
                && let Some(challenge) = oauth::challenge(error)
            {
                // Bind a token obtained for a server to that endpoint even
                // when the original URI declared multiple load-balanced hosts.
                params.insert("host".into(), host);
                params.insert("port".into(), port.to_string());
                if let Some(addr) = addr {
                    params.insert("hostaddr".into(), addr.to_string());
                } else {
                    params.remove("hostaddr");
                }
                oauth::authorize(&mut params, Some(challenge))?;
                return self.connect_resolved(params, service);
            }
            if let Err(error) = &result
                && let Some(next) = policy.fallback(error)
            {
                config.ssl_mode(next);
                connector = if next == SslMode::Disable {
                    None
                } else {
                    Some(tls::connector(&params, policy, !self.never_password)?)
                };
                result = open(&config, connector.clone());
            }
            let should_prompt = result.as_ref().is_err_and(|e| {
                e.code().is_some_and(|c| c.code() == "28P01")
                    || describe(e) == "no password supplied"
            });
            if !oauth && should_prompt && !self.never_password && std::io::stdin().is_terminal() {
                let pw = auth::prompt(&user)?;
                config.password(&pw);
                password = Some(pw);
                result = open(&config, connector.clone());
            }
            match result {
                Ok(client) => {
                    if self.keyring
                        && let Some(pw) = password.filter(|v| !v.is_empty())
                    {
                        auth::keyring_set(&key, &pw);
                    }
                    return Ok(Connection {
                        client,
                        host,
                        port,
                        user,
                        database: params["dbname"].clone(),
                        service,
                        config,
                        connector,
                        notices,
                        tunnel,
                    });
                }
                Err(e) => {
                    let message = describe(&e);
                    if socket && message.starts_with("No such file or directory") {
                        errors.push(format!("connection is bad: connection to server on socket \"{host}/.s.PGSQL.{port}\" failed: No such file or directory\n\tIs the server running locally and accepting connections on that socket?"));
                    } else {
                        errors.push(format!("connection failed: connection to server at \"{host}\", port {port} failed: {message}"));
                    }
                    if should_prompt || e.as_db_error().is_some() {
                        break;
                    }
                }
            }
        }
        Err(errors.join("\n"))
    }
}
