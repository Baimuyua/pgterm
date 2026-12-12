//! Authenticated forwarding for the lifetime of a connection and its replicas.
//! The SSH endpoint is verified before any authentication material is offered.
use crate::{Options, params::home_file};
use regex::Regex;
use russh::{
    client,
    keys::{self, PrivateKeyWithHashAlg, PublicKeyOrCertificate},
};
use std::{io::IsTerminal, path::Path, sync::Arc, time::Duration};
use tokio::{
    net::TcpListener,
    runtime::{Builder, Runtime},
};
use url::Url;

pub(crate) fn select(options: &Options, host: &str) -> Result<Option<String>, String> {
    if let Some(s) = &options.ssh_tunnel {
        return Ok(Some(s.clone()));
    }
    for (name, rules) in [
        (options.dsn_alias.as_deref(), &options.dsn_ssh_tunnels),
        (Some(host), &options.ssh_tunnels),
    ] {
        if let Some(value) = name {
            for (pattern, address) in rules {
                if Regex::new(pattern)
                    .map_err(|e| format!("invalid SSH tunnel pattern: {e}"))?
                    .is_match(value)
                {
                    return Ok(Some(address.clone()));
                }
            }
        }
    }
    Ok(None)
}

struct Bastion {
    host: String,
    port: u16,
}

impl client::Handler for Bastion {
    type Error = russh::Error;
    async fn check_server_key(
        &mut self,
        key: &PublicKeyOrCertificate,
    ) -> Result<bool, Self::Error> {
        let PublicKeyOrCertificate::PublicKey { key, .. } = key else {
            // We do not implement OpenSSH's @cert-authority trust model.
            return Ok(false);
        };
        let Some(path) = home_file(".ssh/known_hosts") else {
            return Ok(false);
        };
        // russh checks ordinary and hashed host names. Its parser skips marker
        // lines, so independently reject keys marked as revoked.
        let Ok(entries) = std::fs::read_to_string(&path) else {
            return Ok(false);
        };
        for line in entries.lines() {
            let mut fields = line.split_whitespace();
            if fields.next() == Some("@revoked") {
                let Some(Ok(revoked)) = fields.nth(2).map(keys::parse_public_key_base64) else {
                    return Ok(false);
                };
                if key.key_data() == revoked.key_data() {
                    return Ok(false);
                }
            }
        }
        Ok(keys::check_known_hosts_path(&self.host, self.port, key, path).unwrap_or(false))
    }
}

struct Credentials {
    host: String,
    port: u16,
    user: String,
    password: Option<String>,
}

fn parse(raw: &str) -> Result<Credentials, String> {
    let raw = if raw.contains("://") {
        raw.to_owned()
    } else {
        format!("ssh://{raw}")
    };
    let url = Url::parse(&raw).map_err(|_| "invalid SSH tunnel URL")?;
    if url.scheme() != "ssh"
        || !matches!(url.path(), "" | "/")
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err("invalid SSH tunnel URL".to_owned());
    }
    let host = url
        .host_str()
        .ok_or("missing SSH host")?
        .trim_matches(['[', ']'])
        .to_owned();
    let port = url.port().unwrap_or(22);
    let user = if url.username().is_empty() {
        whoami::username().map_err(|e| e.to_string())?
    } else {
        crate::params::decode(url.username())?
    };
    let password = url.password().map(crate::params::decode).transpose()?;
    Ok(Credentials {
        host,
        port,
        user,
        password,
    })
}

fn decode_identity(
    pem: &str,
    passphrase: impl FnOnce() -> Option<String>,
) -> Result<keys::PrivateKey, keys::Error> {
    match keys::decode_secret_key(pem, None) {
        Err(error)
            if matches!(error, keys::Error::KeyIsEncrypted)
                || pem
                    .trim_start()
                    .starts_with("-----BEGIN ENCRYPTED PRIVATE KEY-----") =>
        {
            let password = passphrase().ok_or(error)?;
            keys::decode_secret_key(pem, Some(&password))
        }
        result => result,
    }
}

fn load_identity(path: &Path, prompt: bool) -> Option<keys::PrivateKey> {
    let file = std::fs::File::open(path).ok()?;
    let metadata = file.metadata().ok()?;
    if !metadata.is_file() {
        return None;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if metadata.mode() & 0o077 != 0 {
            return None;
        }
    }
    let pem = std::io::read_to_string(file).ok()?;
    decode_identity(&pem, || {
        if prompt && std::io::stdin().is_terminal() {
            rpassword::prompt_password(format!("Enter passphrase for key '{}': ", path.display()))
                .ok()
        } else {
            None
        }
    })
    .ok()
}

async fn authenticate(input: Credentials, prompt: bool) -> Result<client::Handle<Bastion>, String> {
    let Credentials {
        host,
        port,
        user,
        password,
    } = input;
    let handler = Bastion {
        host: host.clone(),
        port,
    };
    let mut session = client::connect(
        Arc::new(client::Config::default()),
        (host.as_str(), port),
        handler,
    )
    .await
    .map_err(|e| {
        format!("SSH connection to {host}:{port} failed: {e} (check ~/.ssh/known_hosts)")
    })?;
    if let Some(password) = password {
        if session
            .authenticate_password(&user, password)
            .await
            .map_err(|e| e.to_string())?
            .success()
        {
            return Ok(session);
        }
        return Err("SSH password authentication failed".into());
    }
    let hash = session
        .best_supported_rsa_hash()
        .await
        .map_err(|e| e.to_string())?
        .flatten();
    #[cfg(unix)]
    if let Ok(mut agent) = keys::agent::client::AgentClient::connect_env().await
        && let Ok(identities) = agent.request_identities().await
    {
        for identity in identities {
            if session
                .authenticate_publickey_with(
                    &user,
                    identity.public_key().into_owned(),
                    hash,
                    &mut agent,
                )
                .await
                .is_ok_and(|r| r.success())
            {
                return Ok(session);
            }
        }
    }
    for name in [".ssh/id_ed25519", ".ssh/id_rsa"] {
        let Some(path) = home_file(name) else {
            continue;
        };
        let Some(key) = load_identity(&path, prompt) else {
            continue;
        };
        let key = PrivateKeyWithHashAlg::new(Arc::new(key), hash);
        if session
            .authenticate_publickey(&user, key)
            .await
            .map_err(|e| e.to_string())?
            .success()
        {
            return Ok(session);
        }
    }
    Err("SSH authentication failed (no accepted key or SSH agent identity)".into())
}

pub(crate) struct Tunnel {
    pub port: u16,
    _runtime: Runtime,
}

impl Tunnel {
    pub(crate) fn start(
        url: &str,
        host: &str,
        port: u16,
        timeout: Option<Duration>,
        prompt: bool,
    ) -> Result<Self, String> {
        let input = parse(url)?;
        let runtime = Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .map_err(|e| e.to_string())?;
        let remote = host.to_owned();
        let port = runtime.block_on(async move {
            let session = match timeout {
                Some(duration) => tokio::time::timeout(duration, authenticate(input, prompt))
                    .await
                    .map_err(|_| "SSH connection timed out")??,
                None => authenticate(input, prompt).await?,
            };
            let listener = TcpListener::bind(("127.0.0.1", 0))
                .await
                .map_err(|e| e.to_string())?;
            let local_port = listener.local_addr().map_err(|e| e.to_string())?.port();
            tokio::spawn(async move {
                while let Ok((mut local, source)) = listener.accept().await {
                    let channel = session
                        .channel_open_direct_tcpip(
                            &remote,
                            u32::from(port),
                            source.ip().to_string(),
                            u32::from(source.port()),
                        )
                        .await;
                    if let Ok(channel) = channel {
                        tokio::spawn(async move {
                            let _ = tokio::io::copy_bidirectional(
                                &mut local,
                                &mut channel.into_stream(),
                            )
                            .await;
                        });
                    }
                }
            });
            Ok::<_, String>(local_port)
        })?;
        Ok(Self {
            port,
            _runtime: runtime,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_encrypted_identities_request_passphrases() {
        use keys::{Algorithm, PrivateKey, ssh_key::LineEnding};
        let mut rng = rand::rng();
        let key = PrivateKey::random(&mut rng, Algorithm::Ed25519).unwrap();
        let pem = key.to_openssh(LineEnding::LF).unwrap();
        assert!(decode_identity(&pem, || panic!("unexpected passphrase prompt")).is_ok());
        let encrypted = key.encrypt(&mut rng, "pgcli-test").unwrap();
        let pem = encrypted.to_openssh(LineEnding::LF).unwrap();
        assert!(decode_identity(&pem, || None).is_err());
        assert_eq!(
            decode_identity(&pem, || Some("pgcli-test".into()))
                .unwrap()
                .public_key(),
            key.public_key()
        );
    }

    #[test]
    fn parse_tunnel_url_without_leaking_credentials() {
        let c = parse("ssh://u%40a:p%3Ass@[::1]:1022").unwrap();
        assert_eq!(c.host, "::1");
        assert_eq!(c.port, 1022);
        assert_eq!(c.user, "u@a");
        assert_eq!(c.password.as_deref(), Some("p:ss"));
        assert_eq!(parse("user@bastion").unwrap().port, 22);
        assert!(parse("https://x").is_err());
    }

    #[test]
    fn explicit_then_alias_then_host() {
        let mut opts = Options {
            dsn_alias: Some("alias".into()),
            ssh_tunnel: Some("explicit".into()),
            dsn_ssh_tunnels: vec![("^al".into(), "from-alias".into())],
            ssh_tunnels: vec![("db".into(), "from-host".into())],
            ..Default::default()
        };
        assert_eq!(select(&opts, "db").unwrap().as_deref(), Some("explicit"));
        opts.ssh_tunnel = None;
        assert_eq!(select(&opts, "db").unwrap().as_deref(), Some("from-alias"));
        opts.dsn_alias = None;
        assert_eq!(select(&opts, "db").unwrap().as_deref(), Some("from-host"));
        assert_eq!(select(&opts, "remote").unwrap(), None);
    }
}
