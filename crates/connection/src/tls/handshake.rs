//! Exercise the real client verifier and key provider without a network socket.
use super::*;
use rustls::{
    CertificateError, ClientConnection, Connection, Error, ServerConfig, ServerConnection,
    server::WebPkiClientVerifier,
};

fn settings() -> Params {
    let home = std::env::var("PGCLI_TEST_HOME").unwrap();
    Params::from([
        ("sslmode".into(), "verify-full".into()),
        ("sslrootcert".into(), format!("{home}/root.crt")),
        ("sslcert".into(), format!("{home}/client.crt")),
        ("sslkey".into(), format!("{home}/client.PEM")),
        ("sslpassword".into(), "temporary phrase".into()),
    ])
}

fn client(params: &Params) -> Result<ClientConfig, String> {
    client_config(params, mode(params, false)?, false)
}

fn transfer(from: &mut Connection, to: &mut Connection) -> Result<(), Error> {
    let mut buf = vec![];
    while from.wants_write() {
        assert!(from.write_tls(&mut buf).unwrap() > 0);
    }
    let mut buf = buf.as_slice();
    while !buf.is_empty() {
        assert!(to.read_tls(&mut buf).unwrap() > 0);
        to.process_new_packets()?;
    }
    Ok(())
}

fn handshake(params: &Params, host: &'static str) -> Result<(), Error> {
    let home = PathBuf::from(std::env::var_os("PGCLI_TEST_HOME").unwrap());
    let verifier = WebPkiClientVerifier::builder(Arc::new(roots(params).unwrap().unwrap()))
        .build()
        .unwrap();
    let config = ServerConfig::builder()
        .with_client_cert_verifier(verifier)
        .with_single_cert(
            certificates(&home.join("server.crt")).unwrap(),
            identity::private_key(&home.join("server.key"), None, false).unwrap(),
        )?;
    let mut server = Connection::Server(ServerConnection::new(Arc::new(config))?);
    let mut client = Connection::Client(ClientConnection::new(
        Arc::new(client(params).unwrap()),
        host.try_into().unwrap(),
    )?);
    for _ in 0..8 {
        transfer(&mut client, &mut server)?;
        transfer(&mut server, &mut client)?;
        if !server.is_handshaking() && !client.is_handshaking() {
            assert_eq!(
                server.peer_certificates().unwrap(),
                certificates(&home.join("client.crt")).unwrap()
            );
            return Ok(());
        }
    }
    panic!("handshake did not complete")
}

#[test]
#[ignore = "generated credentials from check-postgres.sh --tls-only"]
fn encrypted_client_keys() {
    let home = std::env::var("PGCLI_TEST_HOME").unwrap();
    let mut p = settings();
    p.insert("sslcrl".into(), format!("{home}/good/list.crl"));
    for name in ["client.PEM", "client.DER", "client.key"] {
        p.insert("sslkey".into(), format!("{home}/{name}"));
        handshake(&p, "pgcli.test").unwrap();
    }
    p.insert("sslkey".into(), format!("{home}/client.PEM"));
    p.insert("sslpassword".into(), "invalid phrase".into());
    let error = client(&p).unwrap_err();
    assert!(error.contains("decrypt") && !error.contains("invalid phrase"));
    p.remove("sslpassword");
    assert!(client(&p).unwrap_err().contains("requires sslpassword"));
    #[cfg(unix)]
    {
        p.insert("sslkey".into(), format!("{home}/insecure.PEM"));
        assert!(client(&p).unwrap_err().contains("group or world access"));
    }
}

#[test]
#[ignore = "generated credentials from check-postgres.sh --tls-only"]
fn check_crls_and_hostname() {
    let home = std::env::var("PGCLI_TEST_HOME").unwrap();
    let mut p = settings();
    // The separate TLS test HOME contains a default root.crl with this revocation.
    assert!(matches!(
        handshake(&p, "pgcli.test"),
        Err(Error::InvalidCertificate(CertificateError::Revoked))
    ));
    p.insert("sslcrl".into(), format!("{home}/good.der"));
    p.insert("sslcrldir".into(), format!("{home}/good"));
    handshake(&p, "pgcli.test").unwrap();
    assert!(matches!(
        handshake(&p, "wrong.test"),
        Err(Error::InvalidCertificate(
            CertificateError::NotValidForNameContext { .. }
        ))
    ));
    p.insert("sslmode".into(), "verify-ca".into());
    handshake(&p, "wrong.test").unwrap();
    p.insert("sslcrldir".into(), format!("{home}/revoked"));
    assert!(client(&p).unwrap_err().contains("conflicting CRLs"));
    p.remove("sslcrl");
    for mode in ["verify-full", "verify-ca", "require", "prefer", "allow"] {
        p.insert("sslmode".into(), mode.into());
        assert!(matches!(
            handshake(&p, "pgcli.test"),
            Err(Error::InvalidCertificate(CertificateError::Revoked))
        ));
    }
    p.insert("sslcrldir".into(), format!("{home}/empty"));
    assert!(client(&p).unwrap_err().contains("no CRLs"));
    p.remove("sslcrldir");
    p.insert("sslcrl".into(), format!("{home}/root.crt"));
    assert!(client(&p).unwrap_err().contains("no CRLs"));
}

#[test]
#[ignore = "generated credentials from check-postgres.sh --tls-only"]
fn require_a_valid_crl_for_the_issuer() {
    let home = std::env::var("PGCLI_TEST_HOME").unwrap();
    let mut p = settings();
    for mode in ["verify-ca", "verify-full"] {
        p.insert("sslmode".into(), mode.into());
        p.insert("sslcrl".into(), format!("{home}/expired.crl"));
        assert!(matches!(
            handshake(&p, "pgcli.test"),
            Err(Error::InvalidCertificate(
                CertificateError::ExpiredRevocationListContext { .. }
            ))
        ));
        p.insert("sslcrl".into(), format!("{home}/other.crl"));
        assert!(matches!(
            handshake(&p, "pgcli.test"),
            Err(Error::InvalidCertificate(
                CertificateError::UnknownRevocationStatus
            ))
        ));
    }
    p.remove("sslrootcert");
    p.insert("sslmode".into(), "require".into());
    assert!(client(&p).unwrap_err().contains("root certificate file"));
}
