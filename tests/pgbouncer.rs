//! Isolated PgBouncer admin console. No TCP listener, upstream database,
//! credentials or per-user PgBouncer configuration are required.
#![cfg(unix)]
use std::{
    env, fs,
    os::unix::fs::DirBuilderExt,
    path::PathBuf,
    process::{Child, Command, Stdio},
    thread,
    time::Duration,
};

struct Pooler(PathBuf, Option<Child>);
impl Drop for Pooler {
    fn drop(&mut self) {
        if let Some(child) = &mut self.1 {
            let _ = child.kill();
            let _ = child.wait();
        }
        let _ = fs::remove_dir_all(&self.0);
    }
}
#[test]
#[ignore = "requires a local pgbouncer executable"]
fn admin_console_uses_simple_queries_and_skips_refresh() {
    let dir = PathBuf::from(format!("/tmp/pgcli-bouncer-{}", std::process::id()));
    fs::DirBuilder::new().mode(0o700).create(&dir).unwrap();
    let mut guard = Pooler(dir.clone(), None);
    fs::write(dir.join("users.txt"), "\"pgcli_test\" \"\"\n").unwrap();
    fs::write(dir.join("pgbouncer.ini"),format!("[pgbouncer]\nlisten_addr =\nlisten_port = 6432\nunix_socket_dir = {}\nadmin_users = pgcli_test\nauth_file = {}/users.txt\nauth_type = trust\n",dir.display(),dir.display())).unwrap();
    let exe = env::var_os("PGBOUNCER").unwrap_or_else(|| "pgbouncer".into());
    guard.1 = Some(
        Command::new(exe)
            .current_dir(&dir)
            .args(["-q", "pgbouncer.ini"])
            .env_clear()
            .env("HOME", &dir)
            .spawn()
            .unwrap(),
    );
    for _ in 0..150 {
        if dir.join(".s.PGSQL.6432").exists() {
            break;
        }
        thread::sleep(Duration::from_millis(20));
    }
    fs::write(
        dir.join("config"),
        "[main]\nkeyring=False\nlog_level=NONE\ntiming=False\n",
    )
    .unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_pgterm"))
        .env_clear()
        .env("PGCLIRC", dir.join("config"))
        .env("HOME", &dir)
        .env("PGHOST", &dir)
        .env("PGPORT", "6432")
        .env("PGUSER", "pgcli_test")
        .args([
            "pgbouncer",
            "-c",
            "SHOW HELP",
            "-c",
            r"\refresh",
            "-c",
            "SHOW VERSION",
            "-c",
            "SHOW POOLS",
        ])
        .stdin(Stdio::null())
        .output()
        .unwrap();
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(
        out.status.success()
            && text.contains("PgBouncer")
            && text.contains("SHOW")
            && text.contains("Auto-completion refresh can't be started.")
            && text.contains("database"),
        "{text}\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
}
