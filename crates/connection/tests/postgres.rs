//! Use only with the local disposable server created by check-postgres.sh.
mod support;
#[path = "support/tls.rs"]
mod tls;

use pgterm_connection::Options;
use std::{env, thread, time::Duration};

#[test]
#[ignore = "requires check-postgres.sh's disposable SCRAM/TLS server"]
fn authenticated_pg_session() -> Result<(), String> {
    let port = env::var("PGCLI_TEST_PORT").map_err(|_| "test port missing")?;
    let port = port.parse::<u16>().map_err(|_| "invalid port")?;
    let home = env::var("PGCLI_TEST_HOME").map_err(|_| "test home missing")?;
    let settings = Options {
        database: Some("service=testing".into()),
        never_password: true,
        keyring: false,
        ..Options::default()
    };
    let mut conn = settings.connect()?;
    assert_eq!(conn.service.as_deref(), Some("testing"));
    assert_eq!(conn.port, port);
    assert_eq!(conn.host, "pgcli.test");
    let mut switched = conn.switch_database("template1")?;
    for (active, expected) in [(&mut conn, "postgres"), (&mut switched, "template1")] {
        let row = active.client.query_one(
            "SELECT ssl, current_database(), current_setting('application_name') FROM pg_stat_ssl WHERE pid=pg_backend_pid()",
            &[],
        ).map_err(|e| e.to_string())?;
        assert!(row.get::<_, bool>(0));
        assert_eq!(row.get::<_, &str>(1), expected);
        assert_eq!(row.get::<_, &str>(2), "pgcli test");
        assert_eq!(active.database, expected);
        assert_eq!(active.service.as_deref(), Some("testing"));
    }
    conn.client.batch_execute("DO $$ BEGIN RAISE NOTICE 'first' USING DETAIL = 'detail'; RAISE NOTICE 'second'; END $$;").map_err(|e| e.to_string())?;
    assert_eq!(conn.notices(), ["first", "detail", "second"]);
    assert!(conn.notices().is_empty());
    let mut another = conn.reconnect()?;
    let token = conn.cancel_token();
    let cancel = thread::spawn(move || {
        thread::sleep(Duration::from_millis(200));
        token.cancel()
    });
    let error = conn.client.simple_query("SELECT pg_sleep(5)").unwrap_err();
    cancel.join().map_err(|_| "cancellation failed")??;
    assert_eq!(error.code().map(|c| c.code()), Some("57014"));
    for client in [&mut conn.client, &mut another.client] {
        assert_eq!(
            client
                .query_one("SELECT 42::int", &[])
                .unwrap()
                .get::<_, i32>(0),
            42
        );
    }
    let uri = |host: &str, password: &str| Options {
        database: Some(format!(
            "postgresql://postgres:{password}@{host}:{port}/postgres?hostaddr=127.0.0.1&sslmode=verify-full&sslrootcert={home}/root.crt"
        )),
        never_password: true,
        keyring: false,
        ..Options::default()
    };
    let mut direct = uri("pgcli.test", "test%3Aonly").connect()?;
    direct
        .client
        .query_one("SELECT 1", &[])
        .map_err(|e| e.to_string())?;
    let wrong_name = uri("wrong.test", "test%3Aonly")
        .connect()
        .err()
        .ok_or("bad hostname accepted")?;
    assert!(!wrong_name.contains("test:only"));
    assert!(wrong_name.contains("certificate"), "{wrong_name}");
    let wrong_pw = uri("pgcli.test", "secret")
        .connect()
        .err()
        .ok_or("bad password accepted")?;
    assert!(wrong_pw.contains("authentication failed"), "{wrong_pw}");
    assert!(!wrong_pw.contains("secret"));
    let clear = Options {
        database: Some(format!(
            "user=postgres password='test:only' host=127.0.0.1 port={port} sslmode=disable"
        )),
        never_password: true,
        listing: true,
        ..Default::default()
    }
    .connect()?;
    assert_eq!(clear.database, "postgres");
    tls::check_modes(&mut conn, port, &home)?;
    tls::check_client_auth_and_revocation(&mut conn, port, &home)?;
    support::check_tunnel(&home, port, settings)
}

#[test]
#[ignore = "requires check-postgres.sh's disposable self-signed server"]
fn self_signed_pg_session() -> Result<(), String> {
    let port = env::var("PGCLI_TEST_PORT").map_err(|_| "test port missing")?;
    let home = env::var("PGCLI_TEST_HOME").map_err(|_| "test home missing")?;
    tls::check_self_signed(port.parse().map_err(|_| "invalid port")?, &home)
}
