use nix::sys::resource::{UsageWho, getrusage};
use std::{
    env,
    path::Path,
    process::{Command, Stdio},
    time::Instant,
};

// RUSAGE_CHILDREN includes all previously reaped children. Give each sample its
// own parent, and start the clock inside that parent so it adds no startup time.
pub fn measure_child() {
    let mut args = env::args_os().skip(2);
    let mut command = Command::new(args.next().unwrap());
    command.args(args).stdout(Stdio::null());
    let start = Instant::now();
    let status = command.status().unwrap();
    let ms = start.elapsed().as_secs_f64() * 1000.0;
    assert!(status.success(), "client exited with {status}");
    let peak = getrusage(UsageWho::RUSAGE_CHILDREN).unwrap().max_rss();
    assert!(peak > 0, "peak RSS unavailable");
    let mib = peak as f64
        / if cfg!(target_os = "macos") {
            1048576.0
        } else {
            1024.0
        };
    println!("[{ms},{mib}]");
}

pub fn run(home: &Path, client: &Path, args: &[&str], timed: bool) -> Vec<u8> {
    let mut command = if timed {
        let mut parent = Command::new(env::current_exe().unwrap());
        parent.arg("--measure").arg(client);
        parent
    } else {
        Command::new(client)
    };
    let output = command
        .args(args)
        .stdin(Stdio::null())
        .current_dir(home)
        .env_clear()
        .env("HOME", home)
        .env("XDG_CONFIG_HOME", home)
        .env("PATH", env::var_os("PATH").unwrap())
        .env("LANG", "en_US.UTF-8")
        .env("PGCLIRC", home.join("config"))
        .env("PGHOST", "127.0.0.1")
        .env("PGDATABASE", "postgres")
        .env("PGUSER", "postgres")
        .env("PGSSLMODE", "disable")
        .env("PGPORT", env::var("PGCLI_TEST_PORT").unwrap())
        .env("PGPASSWORD", env::var("PGCLI_TEST_PASSWORD").unwrap())
        .output()
        .unwrap();
    assert!(
        output.status.success() && output.stderr.is_empty(),
        "{}: {}\n{}",
        client.display(),
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
    output.stdout
}
