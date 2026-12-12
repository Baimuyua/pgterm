//! PostgreSQL transport preferences, trust roots and client identities.
#[cfg(test)]
mod handshake;
mod identity;
mod revocation;
mod verification;
use crate::params::{Params, home_file};
use postgres::config::SslMode;
use rustls::{
    ClientConfig, RootCertStore,
    client::WebPkiServerVerifier,
    pki_types::{CertificateDer, pem::PemObject},
};
use std::{
    path::{Path, PathBuf},
    sync::{Arc, OnceLock},
};
use tokio_postgres_rustls::MakeRustlsConnect;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Policy {
    Disable,
    Allow,
    Prefer,
    Require,
    VerifyCa,
    VerifyFull,
}

impl Policy {
    pub(crate) fn initial(self) -> SslMode {
        match self {
            Self::Disable | Self::Allow => SslMode::Disable,
            Self::Prefer => SslMode::Prefer,
            Self::Require | Self::VerifyCa | Self::VerifyFull => SslMode::Require,
        }
    }

    pub(crate) fn fallback(self, e: &postgres::Error) -> Option<SslMode> {
        // Only retry transport negotiation or an early server rejection
        // (e.g. a hostssl/hostnossl rule). Don't repeat a failed password.
        let rejected = e.code().is_some_and(|c| c.code() == "28000");
        let handshake = e.to_string() == "error performing TLS handshake";
        match self {
            Self::Allow if rejected || e.is_closed() => Some(SslMode::Require),
            Self::Prefer if rejected || e.is_closed() || handshake => Some(SslMode::Disable),
            _ => None,
        }
    }
}

pub(crate) fn mode(params: &Params, socket: bool) -> Result<Policy, String> {
    let system = params.get("sslrootcert").is_some_and(|s| s == "system");
    let mode = params
        .get("sslmode")
        .map(String::as_str)
        .unwrap_or(if system { "verify-full" } else { "prefer" });
    if system && mode != "verify-full" {
        return Err("sslrootcert=system requires sslmode=verify-full".into());
    }
    let requested = match mode {
        "disable" => Policy::Disable,
        "allow" => Policy::Allow,
        "prefer" => Policy::Prefer,
        "require" => Policy::Require,
        "verify-ca" => Policy::VerifyCa,
        "verify-full" => Policy::VerifyFull,
        _ => return Err("invalid sslmode value".into()),
    };
    if params.get("sslnegotiation").is_some_and(|s| s == "direct")
        && requested.initial() != SslMode::Require
    {
        return Err("sslnegotiation=direct requires sslmode=require or higher".into());
    }
    if socket || requested == Policy::Disable {
        return Ok(Policy::Disable);
    }
    // A failed revocation check must never trigger a plaintext retry.
    if matches!(requested, Policy::Allow | Policy::Prefer)
        && revocation::Sources::resolve(params)?.configured()
    {
        return Ok(Policy::VerifyCa);
    }
    Ok(requested)
}

fn certificates(path: &Path) -> Result<Vec<CertificateDer<'static>>, String> {
    let certs = CertificateDer::pem_file_iter(path)
        .map_err(|e| format!("{}: {e}", path.display()))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| format!("{}: {e}", path.display()))?;
    if certs.is_empty() {
        return Err(format!("no certificates in {}", path.display()));
    }
    Ok(certs)
}

fn identity_file(params: &Params, key: &str, default: &str) -> Option<PathBuf> {
    params
        .get(key)
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .or_else(|| home_file(default).filter(|p| p.exists()))
}

fn roots(params: &Params) -> Result<Option<RootCertStore>, String> {
    let Some(path) = identity_file(params, "sslrootcert", ".postgresql/root.crt") else {
        return Ok(None);
    };
    if path != Path::new("system") {
        let mut store = RootCertStore::empty();
        for cert in certificates(&path)? {
            store
                .add(cert)
                .map_err(|e| format!("invalid root certificate: {e}"))?;
        }
        return Ok(Some(store));
    }
    static SYSTEM: OnceLock<RootCertStore> = OnceLock::new();
    Ok(Some(
        SYSTEM
            .get_or_init(|| {
                let mut store = RootCertStore::empty();
                store.add_parsable_certificates(rustls_native_certs::load_native_certs().certs);
                store
            })
            .clone(),
    ))
}

pub(crate) fn connector(
    params: &Params,
    policy: Policy,
    prompt: bool,
) -> Result<MakeRustlsConnect, String> {
    client_config(params, policy, prompt).map(MakeRustlsConnect::new)
}

fn client_config(params: &Params, policy: Policy, prompt: bool) -> Result<ClientConfig, String> {
    let versions = |key: &str, default| match params.get(key).map(String::as_str) {
        Some("TLSv1.2") => Ok(12),
        Some("TLSv1.3") => Ok(13),
        Some("") | None => Ok(default),
        _ => Err(format!("unsupported {key}")),
    };
    let min = versions("ssl_min_protocol_version", 12)?;
    let max = versions("ssl_max_protocol_version", 13)?;
    let versions = match (min, max) {
        (12, 12) => vec![&rustls::version::TLS12],
        (13, 13) => vec![&rustls::version::TLS13],
        (12, 13) => vec![&rustls::version::TLS13, &rustls::version::TLS12],
        _ => return Err("invalid TLS version range".into()),
    };
    // The application's sole enabled provider is ring. Both versions were
    // checked above, including the user-specified min/max ordering.
    let builder = ClientConfig::builder_with_protocol_versions(&versions);
    let roots = roots(params)?;
    let crls = revocation::Sources::resolve(params)?.load()?;
    if (matches!(policy, Policy::VerifyCa | Policy::VerifyFull) || !crls.is_empty())
        && roots.as_ref().is_none_or(RootCertStore::is_empty)
    {
        return Err("root certificate file is required to verify the server certificate".into());
    }
    let builder = match policy {
        Policy::VerifyFull => {
            let verifier = WebPkiServerVerifier::builder_with_provider(
                Arc::new(roots.expect("checked above")),
                builder.crypto_provider().clone(),
            )
            .with_crls(crls)
            .enforce_revocation_expiration()
            .build()
            .map_err(|e| format!("invalid certificate verifier: {e}"))?;
            builder.with_webpki_verifier(verifier)
        }
        Policy::Disable => return Err("TLS disabled".into()),
        _ => {
            let algorithms = builder.crypto_provider().signature_verification_algorithms;
            builder
                .dangerous()
                .with_custom_certificate_verifier(Arc::new(verification::WithoutHostname {
                    roots,
                    algorithms,
                    crls: crls
                        .iter()
                        .map(|der| webpki::OwnedCertRevocationList::from_der(der).map(Into::into))
                        .collect::<Result<_, _>>()
                        .map_err(|e| format!("invalid certificate revocation list: {e}"))?,
                }))
        }
    };
    let mut config =
        if let Some(cert) = identity_file(params, "sslcert", ".postgresql/postgresql.crt") {
            let key = identity_file(params, "sslkey", ".postgresql/postgresql.key")
                .ok_or("missing client certificate key")?;
            let key =
                identity::private_key(&key, params.get("sslpassword").map(String::as_str), prompt)?;
            builder
                .with_client_auth_cert(certificates(&cert)?, key)
                .map_err(|e| e.to_string())?
        } else {
            if params.contains_key("sslkey") {
                return Err("missing client certificate".into());
            }
            builder.with_no_client_auth()
        };
    if params.get("sslnegotiation").is_some_and(|s| s == "direct") {
        config.alpn_protocols = vec![b"postgresql".to_vec()];
    }
    if let Some(s) = params.get("sslsni") {
        config.enable_sni = match s.as_str() {
            "0" => false,
            "1" => true,
            _ => return Err("invalid sslsni".into()),
        };
    }
    Ok(config)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verification_cannot_be_downgraded() {
        let mut p = Params::from([("sslrootcert".into(), "system".into())]);
        assert_eq!(mode(&p, false), Ok(Policy::VerifyFull));
        p.insert("sslmode".into(), "disable".into());
        assert!(mode(&p, false).is_err());
        p.insert("sslmode".into(), "verify-full".into());
        p.insert("sslrootcert".into(), "/pgcli-test/missing/root.crt".into());
        assert!(connector(&p, Policy::VerifyFull, false).is_err());
    }

    #[test]
    fn revocation_requires_tls_and_a_readable_crl() {
        for key in ["sslcrl", "sslcrldir"] {
            let mut p = Params::from([(key.into(), "/pgcli-test/missing".into())]);
            for mode_name in ["allow", "prefer"] {
                p.insert("sslmode".into(), mode_name.into());
                assert_eq!(mode(&p, false), Ok(Policy::VerifyCa));
                assert_eq!(mode(&p, true), Ok(Policy::Disable));
            }
            assert!(revocation::Sources::resolve(&p).unwrap().load().is_err());
        }
    }
}
