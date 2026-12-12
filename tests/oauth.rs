//! A loopback PostgreSQL SASL endpoint and a separate HTTPS issuer. This
//! exercises the compiled CLI without a public provider or persistent tokens.
use rustls::{
    ServerConfig, ServerConnection, StreamOwned,
    pki_types::{CertificateDer, PrivateKeyDer, pem::PemObject},
};
use std::{
    fs,
    io::{BufRead, BufReader, Read, Write},
    net::{TcpListener, TcpStream},
    path::PathBuf,
    process::Command,
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

type Channel = StreamOwned<ServerConnection, TcpStream>;
fn accept(listener: &TcpListener, tls: &Arc<ServerConfig>, postgres: bool) -> Channel {
    listener.set_nonblocking(true).unwrap();
    let deadline = Instant::now() + Duration::from_secs(15);
    let mut stream = loop {
        if let Ok((socket, _)) = listener.accept() {
            break socket;
        }
        assert!(Instant::now() < deadline, "no connection received");
        thread::sleep(Duration::from_millis(10));
    };
    stream.set_nonblocking(false).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    if postgres {
        let mut ssl = [0; 8];
        stream.read_exact(&mut ssl).unwrap();
        assert_eq!(&ssl, b"\0\0\0\x08\x04\xd2\x16\x2f");
        stream.write_all(b"S").unwrap();
    }
    StreamOwned::new(ServerConnection::new(tls.clone()).unwrap(), stream)
}
fn send(io: &mut Channel, kind: u8, body: &[u8]) {
    io.write_all(&[kind]).unwrap();
    io.write_all(&((body.len() + 4) as u32).to_be_bytes())
        .unwrap();
    io.write_all(body).unwrap();
    io.flush().unwrap();
}
fn receive(io: &mut Channel, kind: Option<u8>) -> Vec<u8> {
    if let Some(expected) = kind {
        let mut byte = [0];
        io.read_exact(&mut byte).unwrap();
        assert_eq!(byte[0], expected);
    }
    let mut size = [0; 4];
    io.read_exact(&mut size).unwrap();
    let mut data = vec![0; u32::from_be_bytes(size) as usize - 4];
    io.read_exact(&mut data).unwrap();
    data
}
fn sasl(listener: &TcpListener, tls: &Arc<ServerConfig>, discovery: Option<&str>) {
    let mut io = accept(listener, tls, true);
    let startup = receive(&mut io, None);
    assert!(!String::from_utf8_lossy(&startup).contains("local.access"));
    send(&mut io, b'R', b"\0\0\0\x0aOAUTHBEARER\0\0");
    let initial = receive(&mut io, Some(b'p'));
    assert!(initial.starts_with(b"OAUTHBEARER\0"));
    if let Some(issuer) = discovery {
        assert!(initial.ends_with(b"n,,\x01auth=\x01\x01"));
        let challenge = format!(
            "\x00\x00\x00\x0b{{\"status\":\"invalid_token\",\"openid-configuration\":\"{issuer}/.well-known/openid-configuration\",\"scope\":\"read\"}}"
        );
        send(&mut io, b'R', challenge.as_bytes());
        assert_eq!(receive(&mut io, Some(b'p')), b"\x01");
        send(&mut io, b'E', b"SFATAL\0C28000\0Mneed token\0\0");
        io.conn.send_close_notify();
        let _ = io.flush();
        return;
    }
    assert!(initial.ends_with(b"n,,\x01auth=Bearer local.access\x01\x01"));
    send(&mut io, b'R', &[0; 4]);
    send(&mut io, b'Z', b"I");
    assert_eq!(receive(&mut io, Some(b'Q')), b"SELECT 1\0");
    send(&mut io, b'C', b"SELECT 1\0");
    send(&mut io, b'Z', b"I");
    let mut end = [0; 5];
    let _ = io.read(&mut end);
}
fn serve_issuer(listener: TcpListener, tls: Arc<ServerConfig>, issuer: String) {
    for (method, path, reply) in [
        (
            "GET",
            "/.well-known/openid-configuration",
            format!(
                r#"{{"issuer":"{issuer}","device_authorization_endpoint":"{issuer}/device","token_endpoint":"{issuer}/token"}}"#
            ),
        ),
        (
            "POST",
            "/device",
            format!(
                r#"{{"device_code":"temporary-device","user_code":"TEST-ONLY","verification_uri":"{issuer}/verify","expires_in":30,"interval":1}}"#
            ),
        ),
        (
            "POST",
            "/token",
            r#"{"error":"authorization_pending"}"#.into(),
        ),
        (
            "POST",
            "/token",
            r#"{"token_type":"Bearer","access_token":"local.access"}"#.into(),
        ),
    ] {
        let io = accept(&listener, &tls, false);
        let mut reader = BufReader::new(io);
        let mut headers = String::new();
        while !headers.ends_with("\r\n\r\n") {
            assert_ne!(reader.read_line(&mut headers).unwrap(), 0);
        }
        assert!(headers.starts_with(&format!("{method} {path} ")));
        let size = headers
            .to_lowercase()
            .lines()
            .find_map(|s| s.strip_prefix("content-length: ")?.parse::<usize>().ok())
            .unwrap_or(0);
        let mut form = vec![0; size];
        reader.read_exact(&mut form).unwrap();
        let body = String::from_utf8(form).unwrap();
        if method == "POST" {
            assert!(body.contains("client_id=local-client"));
        }
        if path == "/token" {
            assert!(body.contains("device_code=temporary-device"));
        }
        if path == "/device" {
            assert!(body.contains("scope=read"));
        }
        let status = if reply.contains("authorization_pending") {
            "400 Bad Request"
        } else {
            "200 OK"
        };
        write!(reader.get_mut(),"HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}",reply.len()).unwrap();
        reader.get_mut().flush().unwrap();
    }
}

#[test]
#[ignore = "crates/connection/check-postgres.sh --oauth-only"]
fn oauth_login_with_token_and_device_flow() {
    let home = PathBuf::from(std::env::var_os("PGCLI_TEST_HOME").unwrap());
    let tls = Arc::new(
        ServerConfig::builder()
            .with_no_client_auth()
            .with_single_cert(
                vec![CertificateDer::from_pem_file(home.join("server.crt")).unwrap()],
                PrivateKeyDer::from_pem_file(home.join("server.key")).unwrap(),
            )
            .unwrap(),
    );
    let pg = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = pg.local_addr().unwrap().port();
    let web = TcpListener::bind("127.0.0.1:0").unwrap();
    let iss = format!("https://{}", web.local_addr().unwrap());
    let provider = thread::spawn({
        let tls = tls.clone();
        let issuer = iss.clone();
        move || serve_issuer(web, tls, issuer)
    });
    let server = thread::spawn({
        let issuer = iss.clone();
        move || {
            sasl(&pg, &tls, None);
            sasl(&pg, &tls, Some(&issuer));
            sasl(&pg, &tls, None);
        }
    });
    let config = home.join("oauth.ini");
    fs::write(
        &config,
        "[main]\nlog_level = NONE\nkeyring = False\nuse_local_timezone = False\n",
    )
    .unwrap();
    for auth in [
        "oauth_token=local.access".to_owned(),
        format!("oauth_issuer={iss} oauth_client_id=local-client"),
    ] {
        let result=Command::new(env!("CARGO_BIN_EXE_pgterm")).env_clear().env("HOME",&home)
          .env("SSL_CERT_FILE",home.join("root.crt")).env("PGSSLROOTCERT",home.join("root.crt"))
          .env("PGCLIRC",&config)
          .args(["--ping",&format!("host=127.0.0.1 port={port} sslmode=verify-full user=sample dbname=postgres {auth}")])
          .output().unwrap();
        let error = String::from_utf8_lossy(&result.stderr);
        assert!(result.status.success(), "{error}");
        assert_eq!(result.stdout, b"PONG\n");
        assert!(!error.contains("local.access") && !error.contains("temporary-device"));
    }
    provider.join().unwrap();
    server.join().unwrap();
}
