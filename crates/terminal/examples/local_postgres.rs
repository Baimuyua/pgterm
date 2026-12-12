//! Exercise the editor end to end against a local PostgreSQL test database.
//! No password, query, or result is passed through a shell or Python process.
use pgterm_terminal::{ConnectionInfo, Editor, Input, Settings};
use postgres::{Config, NoTls, SimpleQueryMessage};
use std::{env, error::Error, io, net::IpAddr, path::Path, time::Duration};

fn main() -> Result<(), Box<dyn Error>> {
    let host = env::var("PGHOST")?;
    if !Path::new(&host).is_absolute() && !host.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback()) {
        return Err("the example accepts only a local Unix socket or loopback IP".into());
    }
    if let Ok(mode) = env::var("PGSSLMODE")
        && mode != "disable"
    {
        return Err("TLS requested; this local-only example does not implement TLS".into());
    }
    let port = env::var("PGPORT")
        .unwrap_or_else(|_| "5432".into())
        .parse()?;
    let user = env::var("PGUSER")?;
    let database = env::var("PGDATABASE")?;
    let mut cfg = Config::new();
    cfg.host(&host)
        .port(port)
        .user(&user)
        .dbname(&database)
        .application_name("pgterm-terminal-example")
        .connect_timeout(Duration::from_secs(5));
    if let Ok(password) = env::var("PGPASSWORD") {
        cfg.password(password);
    }
    let mut client = cfg.connect(NoTls)?;
    let mut info = ConnectionInfo {
        host,
        user,
        database,
        port: Some(port),
        ..Default::default()
    };
    let row = client.query_one(
        "SELECT pg_backend_pid(), current_setting('is_superuser')",
        &[],
    )?;
    info.pid = Some(row.try_get(0)?);
    info.superuser = row.try_get::<_, &str>(1)? == "on";
    let settings = Settings {
        history_file: env::var_os("PGCLI_DEMO_HISTORY").map(Into::into),
        ..Settings::default()
    };
    let mut editor = Editor::new(settings)?;
    let rows = client.query("SELECT tablename::text FROM pg_catalog.pg_tables WHERE schemaname = ANY(current_schemas(false)) ORDER BY tablename",&[])?;
    editor.catalog().replace_names(
        rows.into_iter()
            .map(|r| r.try_get(0))
            .collect::<Result<Vec<_>, _>>()?,
    );
    loop {
        let sql = match editor.read(&info, false)? {
            Input::End => break,
            Input::Interrupted => continue,
            Input::Submitted(s) => s,
        };
        if matches!(sql.trim(), r"\q" | ":q" | "exit" | "quit") {
            break;
        }
        if sql.trim().is_empty() {
            continue;
        }
        let statement = if editor.modes().explain() {
            format!("EXPLAIN {sql}")
        } else {
            sql
        };
        match client.simple_query(&statement) {
            Ok(messages) => print_results(messages)?,
            Err(err) => eprintln!(
                "{}",
                err.as_db_error()
                    .map_or_else(|| err.to_string(), |e| e.message().to_owned())
            ),
        }
    }
    Ok(())
}

fn print_results(messages: Vec<SimpleQueryMessage>) -> Result<(), Box<dyn Error>> {
    use std::io::Write;
    let stdout = io::stdout();
    let mut out = stdout.lock();
    for msg in messages {
        match msg {
            SimpleQueryMessage::RowDescription(cols) => writeln!(
                out,
                "{}",
                cols.iter().map(|c| c.name()).collect::<Vec<_>>().join("\t")
            )?,
            SimpleQueryMessage::Row(row) => {
                let cols = (0..row.len())
                    .map(|i| row.try_get(i).map(|v| v.unwrap_or("<null>")))
                    .collect::<Result<Vec<_>, _>>()?;
                writeln!(out, "{}", cols.join("\t"))?;
            }
            _ => (),
        }
    }
    Ok(())
}
