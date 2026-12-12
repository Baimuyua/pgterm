use std::{
    env, fs,
    path::PathBuf,
    process::Command,
    sync::atomic::{AtomicUsize, Ordering},
};

/// Use a separate config and an empty executable search path for every test.
/// Never inherit a developer's database settings, passwords, editor or pager.
pub struct Home(pub PathBuf);

impl Home {
    pub fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let dir = env::temp_dir().join(format!(
            "pgcli-test-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&dir).unwrap();
        let home = Self(dir);
        fs::write(
            home.0.join("bad.ini"),
            "[alias_dsn]\na = first\na = duplicate\n",
        )
        .unwrap();
        fs::create_dir_all(home.0.join("fixtures/pgcli")).unwrap();
        fs::write(
            home.0.join("fixtures/pgcli/config"),
            include_bytes!("fixtures/pgcli/config"),
        )
        .unwrap();
        fs::write(
            home.0.join("fixtures/query.sql"),
            include_bytes!("fixtures/query.sql"),
        )
        .unwrap();
        home
    }

    pub fn cli(&self, postgres: bool) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_pgterm"));
        command
            .current_dir(&self.0)
            .env_clear()
            .env("PATH", "/nonexistent")
            .env("LANG", "en_US.UTF-8")
            .env("TERM", "dumb")
            .env("HOME", &self.0)
            .env("XDG_CONFIG_HOME", "fixtures")
            .env("PGCLIRC", "fixtures/pgcli/config")
            .env("PGUSER", "postgres")
            .env("PGDATABASE", "postgres")
            .env("PGCONNECT_TIMEOUT", "1");
        if postgres {
            let port = env::var("PGCLI_TEST_PORT").unwrap().parse::<u16>().unwrap();
            command
                .env("PGHOST", "127.0.0.1")
                .env("PGPORT", port.to_string())
                .env("PGPASSWORD", env::var("PGCLI_TEST_PASSWORD").unwrap());
        } else {
            command
                .env("PGHOST", "/pgcli-no-server")
                .env("PGPORT", "55488");
        }
        command
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
