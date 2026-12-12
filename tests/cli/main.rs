mod compatibility;
mod replay;
mod support;
#[cfg(unix)]
mod terminal;

use std::{fs, io::Write, process::Stdio};
use support::Home;

#[test]
#[ignore = "use scripts/check-postgres.sh with a disposable local PostgreSQL instance"]
fn batch_commands_on_postgres() {
    let home = Home::new();
    let run = |args: &[&str], stdin: &str| {
        let mut child = home
            .cli(true)
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(stdin.as_bytes())
            .unwrap();
        let output = child.wait_with_output().unwrap();
        assert!(
            output.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap()
    };

    assert_eq!(run(&["--ping"], ""), "PONG\n");
    assert_eq!(run(&["-t"], "select '上海', 42;"), "上海  42\n");
    let sql = run(&["-c", "BEGIN; SELECT 1 AS id; ROLLBACK"], "");
    assert!(
        sql.starts_with("BEGIN\n") && sql.ends_with("ROLLBACK\n"),
        "{sql}"
    );
    let guarded = run(
        &[
            "--warn",
            "moderate",
            "-c",
            "UPDATE missing_table SET id = 1",
        ],
        "",
    );
    assert!(
        guarded.contains("Destructive statements must be run within a transaction."),
        "{guarded}"
    );

    fs::write(home.0.join("rows.csv"), "1,甲\n2,乙\n").unwrap();
    fs::write(
        home.0.join("commands.sql"),
        "\\echo batch\nSELECT true AS enabled;\n",
    )
    .unwrap();
    let file = run(&["-f", "commands.sql"], "");
    assert!(
        file.contains("batch\n") && file.contains("| True") && file.ends_with("SELECT 1\n"),
        "{file}"
    );
    let copied = run(
        &[
            "-c",
            "CREATE TEMP TABLE imported(id integer, name text)",
            "-c",
            r"\copy imported FROM 'rows.csv' WITH (FORMAT csv)",
            "-c",
            r"\T csv",
            "-c",
            "SELECT * FROM imported ORDER BY id",
        ],
        "",
    );
    assert!(copied.contains("\"1\",\"甲\"\n\"2\",\"乙\""), "{copied}");
    let saved = run(
        &[
            "-c",
            r"\ns twice SELECT 21 * 2 AS answer",
            "-c",
            r"\o saved.txt",
            "-c",
            r"\n twice",
            "-c",
            r"\o",
        ],
        "",
    );
    assert!(saved.contains("Output capture disabled"), "{saved}");
    assert!(
        fs::read_to_string(home.0.join("saved.txt"))
            .unwrap()
            .contains("42")
    );
    assert!(run(&["-c", r"\n twice"], "").contains("42"));
    let notify = run(
        &["-c", "LISTEN pgcli_rust", "-c", "NOTIFY pgcli_rust, '测试'"],
        "",
    );
    assert!(
        notify.contains("Notification received on channel \"pgcli_rust\"")
            && notify.contains("测试"),
        "{notify}"
    );
}
