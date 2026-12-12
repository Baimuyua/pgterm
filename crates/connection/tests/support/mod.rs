//! Disposable SSH bastion. Only the PostgreSQL test server can be forwarded.
use pgterm_connection::Options;
use russh::{
    Channel,
    keys::{Algorithm, PrivateKey, PublicKey, load_public_key},
    server::{self, Auth, ChannelOpenHandle, Msg, Session, VerifiedPublicKey},
};
use std::{env, fs, path::Path, sync::Arc, time::Duration};
use tokio::{
    net::{TcpListener, TcpStream},
    runtime::Builder,
};

#[derive(Clone)]
struct Forwarder {
    db_port: u16,
    agent_key: PublicKey,
}

impl server::Handler for Forwarder {
    type Error = russh::Error;

    async fn auth_password(&mut self, user: &str, pass: &str) -> Result<Auth, Self::Error> {
        Ok(if user == "tunnel" && pass == "local" {
            Auth::Accept
        } else {
            Auth::reject()
        })
    }

    async fn auth_publickey(
        &mut self,
        user: &str,
        key: VerifiedPublicKey<'_>,
    ) -> Result<Auth, Self::Error> {
        Ok(
            if user == "agent" && key.public_key.key_data() == self.agent_key.key_data() {
                Auth::Accept
            } else {
                Auth::reject()
            },
        )
    }

    async fn channel_open_direct_tcpip(
        &mut self,
        channel: Channel<Msg>,
        host: &str,
        port: u32,
        _: &str,
        _: u32,
        reply: ChannelOpenHandle,
        _: &mut Session,
    ) -> Result<(), Self::Error> {
        if host == "pgcli.test" && port == u32::from(self.db_port) {
            let mut tcp = TcpStream::connect(("127.0.0.1", self.db_port)).await?;
            reply.accept().await;
            tokio::spawn(async move {
                let _ = tokio::io::copy_bidirectional(&mut tcp, &mut channel.into_stream()).await;
            });
        }
        Ok(())
    }
}

pub(super) fn check_tunnel(home: &str, db_port: u16, mut options: Options) -> Result<(), String> {
    let home = Path::new(home);
    assert_eq!(env::home_dir().as_deref(), Some(home));
    assert!(
        home.file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("pgcli-transport.")
    );
    let directory = home.join(".ssh");
    fs::create_dir(&directory).map_err(|e| e.to_string())?;
    let file = directory.join("known_hosts");
    let forwarder = Forwarder {
        db_port,
        agent_key: load_public_key(home.join("agent_key.pub")).unwrap(),
    };
    let key = PrivateKey::random(&mut rand::rng(), Algorithm::Ed25519).unwrap();
    let public = key.public_key().to_openssh().unwrap();
    let ca = PrivateKey::random(&mut rand::rng(), Algorithm::Ed25519).unwrap();
    let mut builder = russh::keys::ssh_key::certificate::Builder::new_with_random_nonce(
        &mut rand::rng(),
        key.public_key(),
        0,
        4_102_444_800,
    )
    .unwrap();
    builder
        .cert_type(russh::keys::ssh_key::certificate::CertType::Host)
        .unwrap();
    builder.valid_principal("127.0.0.1").unwrap();
    let certificate = builder.sign(&ca).unwrap();
    let runtime = Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .unwrap();
    let port = runtime.block_on(async {
        let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let config = Arc::new(server::Config {
            keys: vec![key],
            certificates: vec![certificate],
            auth_rejection_time: Duration::from_millis(1),
            ..Default::default()
        });
        tokio::spawn(async move {
            while let Ok((socket, _)) = listener.accept().await {
                let config = config.clone();
                let forwarder = forwarder.clone();
                tokio::spawn(async move {
                    if let Ok(session) = server::run_stream(config, socket, forwarder).await {
                        let _ = session.await;
                    }
                });
            }
        });
        port
    });
    options.ssh_tunnel = Some(format!("ssh://tunnel:local@127.0.0.1:{port}"));
    options.timeout = Some(5);
    let rejected = |c: &Options| -> Result<(), String> {
        let message = c.connect().err().ok_or("untrusted SSH host key accepted")?;
        assert!(message.contains("known_hosts"), "{message}");
        assert!(!message.contains("tunnel:local"));
        Ok(())
    };
    rejected(&options)?;
    let other = PrivateKey::random(&mut rand::rng(), Algorithm::Ed25519).unwrap();
    let record = |k: &str| format!("[127.0.0.1]:{port} {k}\n");
    fs::write(&file, record(&other.public_key().to_openssh().unwrap())).unwrap();
    rejected(&options)?;
    fs::write(&file, format!("{}@revoked * {public}\n", record(&public))).unwrap();
    rejected(&options)?;
    fs::write(&file, record(&public)).unwrap();
    let conn = options.connect()?;
    assert_eq!(conn.host, "pgcli.test");
    assert_eq!(conn.port, db_port);
    let mut copy = conn.reconnect()?;
    drop(conn);
    let row = copy
        .client
        .query_one(
            "SELECT ssl FROM pg_stat_ssl WHERE pid=pg_backend_pid()",
            &[],
        )
        .map_err(|e| e.to_string())?;
    assert!(row.get::<_, bool>(0));
    // No ordinary host key in this file. A successful connection now requires a
    // negotiated host certificate signed by the matching CA.
    let authority = ca.public_key().to_openssh().unwrap();
    let trusted = format!("@cert-authority {}", record(&authority));
    fs::write(
        &file,
        format!(
            "@cert-authority {}",
            record(&other.public_key().to_openssh().unwrap())
        ),
    )
    .unwrap();
    rejected(&options)?;
    for revoked in [&authority, &public] {
        fs::write(&file, format!("{trusted}@revoked * {revoked}\n")).unwrap();
        rejected(&options)?;
    }
    fs::write(&file, &trusted).unwrap();
    let mut by_ca = options.connect()?.switch_database("template1")?;
    let row = by_ca
        .client
        .query_one("SELECT current_database()", &[])
        .map_err(|e| e.to_string())?;
    assert_eq!(row.get::<_, String>(0), "template1");
    fs::write(&file, record(&public)).unwrap();
    options.ssh_tunnel = Some(format!("ssh://agent@127.0.0.1:{port}"));
    assert_eq!(env::var_os("SSH_AUTH_SOCK").unwrap(), home.join("agent"));
    let mut by_agent = options.connect()?;
    by_agent
        .client
        .simple_query("SELECT 1")
        .map_err(|e| e.to_string())?;
    Ok(())
}
