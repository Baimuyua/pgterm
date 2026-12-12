use pgterm_connection::{Connection, Options};

fn connect(port: u16, host: &str, user: &str, params: &str) -> Result<bool, String> {
    let mut connection = Options {
        database: Some(format!(
            "dbname=postgres host={host} hostaddr=127.0.0.1 port={port} user={user} password='test:only' {params}"
        )),
        never_password: true,
        ..Default::default()
    }
    .connect()?;
    let row = connection
        .client
        .query_one(
            "SELECT ssl FROM pg_stat_ssl WHERE pid=pg_backend_pid()",
            &[],
        )
        .map_err(|e| e.to_string())?;
    Ok(row.get(0))
}

pub(super) fn check_modes(conn: &mut Connection, port: u16, home: &str) -> Result<(), String> {
    conn.client.batch_execute(
        "CREATE ROLE sslonly LOGIN PASSWORD 'test:only'; CREATE ROLE clearonly LOGIN PASSWORD 'test:only';"
    ).map_err(|e| e.to_string())?;
    let pg = |user, params: &str| connect(port, "wrong.test", user, params);
    assert!(pg("postgres", "")?);
    assert!(!pg("postgres", "sslmode=allow")?);
    assert!(pg("sslonly", "sslmode=allow")?);
    assert!(!pg("clearonly", "sslmode=prefer")?);
    assert!(pg("clearonly", "sslmode=require").is_err());
    assert!(pg("sslonly", "sslmode=disable").is_err());
    for version in ["TLSv1.2", "TLSv1.3"] {
        assert!(pg(
            "postgres",
            &format!(
                "sslmode=require channel_binding=require ssl_min_protocol_version={version} ssl_max_protocol_version={version}"
            )
        )?);
    }
    for mode in ["require", "verify-ca"] {
        assert!(pg(
            "postgres",
            &format!("sslmode={mode} sslrootcert='{home}/root.crt'")
        )?);
        assert!(
            pg(
                "postgres",
                &format!("sslmode={mode} sslrootcert='{home}/self.crt'")
            )
            .is_err()
        );
    }
    for mode in ["verify-ca", "verify-full"] {
        assert!(pg("postgres", &format!("sslmode={mode}")).is_err());
    }
    Ok(())
}

pub(super) fn check_self_signed(port: u16, home: &str) -> Result<(), String> {
    let pg = |params: &str| connect(port, "pgcli.test", "postgres", params);
    assert!(pg("sslmode=require")?);
    assert!(pg("sslmode=prefer")?);
    for mode in ["require", "verify-ca", "verify-full"] {
        let error = pg(&format!("sslmode={mode} sslrootcert='{home}/root.crt'"))
            .expect_err("untrusted self-signed server certificate accepted");
        assert!(error.contains("certificate"), "{error}");
    }
    Ok(())
}

pub(super) fn check_client_auth_and_revocation(
    conn: &mut Connection,
    port: u16,
    home: &str,
) -> Result<(), String> {
    conn.client
        .batch_execute("CREATE ROLE pgcli_cert LOGIN")
        .map_err(|e| e.to_string())?;
    let pg = |params: &str| connect(port, "pgcli.test", "pgcli_cert", params);
    let params = format!(
        "sslmode=verify-full sslrootcert='{home}/root.crt' sslcert='{home}/client.crt' sslkey='{home}/client.PEM'"
    );
    let m_tls = format!("{params} sslpassword='temporary phrase'");
    assert!(pg(&format!("{m_tls} sslcrl='{home}/good/list.crl'"))?);
    assert!(pg(&format!("{m_tls} sslcrldir='{home}/good'"))?);
    for input in ["", "sslpassword='invalid phrase'"] {
        let error = pg(&format!("{params} {input}")).expect_err("client key accepted");
        assert!(error.contains("sslpassword"), "{error}");
        assert!(!error.contains("invalid phrase"));
    }
    // A plaintext retry would succeed as postgres and conceal this error.
    for mode in ["prefer", "allow", "require", "verify-ca", "verify-full"] {
        let error = connect(
            port,
            "pgcli.test",
            "postgres",
            &format!("sslmode={mode} sslrootcert='{home}/root.crt' sslcrldir='{home}/revoked'"),
        )
        .expect_err("revoked certificate accepted");
        assert!(error.to_ascii_lowercase().contains("revoked"), "{error}");
    }
    Ok(())
}
