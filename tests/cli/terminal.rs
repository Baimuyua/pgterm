use super::support::Home;
#[path = "../support/terminal.rs"]
mod pty;
use pty::Terminal;
use std::{fs, io::Read, process::Command, thread, time::Duration};

impl Terminal {
    fn start(h: &Home, config: &str) -> Self {
        let editor = h.0.join("editor.sh");
        fs::write(&editor, "printf 'SELECT 12000 + 345 AS edited;' > \"$1\"\n").unwrap();
        fs::write(h.0.join("fixtures/pgcli/config"),format!("[main]\nkeyring=False\nuse_local_timezone=False\nlog_level=NONE\nauto_suggest=False\nshow_bottom_toolbar=False\ntiming=False\nmulti_line=False\n{config}\n")).unwrap();
        Terminal::spawn(
            h.cli(true)
                .env("TERM", "xterm-256color")
                .env("PSQL_EDITOR", format!("/bin/sh {}", editor.display()))
                .args([
                    "--less-chatty",
                    "--single-connection",
                    "--prompt",
                    "AUDIT> ",
                ]),
            "AUDIT> ",
        )
    }
}

#[test]
#[ignore = "scripts/check-postgres.sh"]
fn edits_wait_for_confirmation_and_history_accepts_the_match() {
    let h = Home::new();
    let mut t = Terminal::start(&h, "");
    let text = t.expect("\\e\r", "edited");
    assert!(!text.contains("12345"), "{text}");
    t.expect("\r", "12345");
    t.expect("SELECT 47000 + 77 AS HISTMARK;\r", "47077");
    t.expect("\x12", "reverse-search");
    t.expect("histmark", "HISTMARK");
    t.expect("\r", "HISTMARK");
    t.expect("\r", "47077");
    t.expect("SELECT 10 \\e\r", "edited");
    t.expect("\x03", "AUDIT> ");
    t.expect("SELECT 33000+44;\r", "33044");
}

#[test]
#[ignore = "scripts/check-postgres.sh"]
fn reconnect_retries_once_or_asks_then_keeps_the_new_connection() {
    for retry in [true, false] {
        let h = Home::new();
        let mut t = Terminal::start(&h, &format!("auto_retry_closed_connection = {retry}"));
        t.expect("SET idle_session_timeout='400ms';\r", "SET\r\n");
        thread::sleep(Duration::from_millis(850));
        if retry {
            t.expect("SELECT 65000 + 87 AS resumed;\r", "65087");
        } else {
            t.expect("SELECT 65000 + 87 AS resumed;\r", "Run the query");
            t.expect("y\r", "65087");
        }
        t.expect("SELECT 66000 + 88 AS nextquery;\r", "66088");
    }
}

#[test]
#[ignore = "scripts/check-postgres.sh"]
fn command_line_password_disappears_after_startup() {
    let h = Home::new();
    let port = std::env::var("PGCLI_TEST_PORT").unwrap();
    let passwd = std::env::var("PGCLI_TEST_PASSWORD").unwrap();
    let uri = format!("postgres://postgres:{passwd}@127.0.0.1:{port}/postgres");
    let mut child = h
        .cli(true)
        .env_remove("PGPASSWORD")
        .arg(&uri)
        .args(["-t", "-c", "SELECT 128; SELECT pg_sleep(0.75)"])
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let mut buf = [0; 4];
    child.stdout.take().unwrap().read_exact(&mut buf).unwrap();
    assert_eq!(&buf, b"128\n");
    let title = Command::new("/bin/ps")
        .args(["-p", &child.id().to_string(), "-o", "command="])
        .output()
        .unwrap();
    let _ = child.wait();
    assert!(title.status.success());
    let args = String::from_utf8_lossy(&title.stdout);
    assert!(args.contains("pgterm") && !args.contains(&passwd));
}

#[test]
#[ignore = "scripts/check-postgres.sh"]
fn function_and_view_edits_use_the_right_definitions_and_wait() {
    let h = Home::new();
    let mut t = Terminal::start(&h, "");
    fs::write(
        h.0.join("editor.sh"),
        "/bin/cat \"$1\" > definition.sql\nprintf 'SELECT 12000 + 345 AS edited;' > \"$1\"\n",
    )
    .unwrap();
    t.expect(
        "CREATE MATERIALIZED VIEW mat_edit_test AS SELECT 1 AS n;\r",
        "SELECT 1\r\n",
    );
    for (command, expected) in [
        ("\\ef pg_catalog.now\r", "FUNCTION pg_catalog.now()"),
        (
            "\\ef pg_catalog.lower(text)\r",
            "FUNCTION pg_catalog.lower(text)",
        ),
        (
            "\\ev pg_catalog.pg_tables\r",
            "CREATE OR REPLACE VIEW pg_catalog.pg_tables",
        ),
        (
            "\\ev mat_edit_test\r",
            "CREATE MATERIALIZED VIEW public.mat_edit_test",
        ),
    ] {
        let text = t.expect(command, "edited");
        assert!(!text.contains("12345"), "{text}");
        let definition = fs::read_to_string(h.0.join("definition.sql")).unwrap();
        assert!(definition.contains(expected), "{definition}");
        t.expect("\x03", "AUDIT> ");
    }
    t.expect("SELECT 33000+95;\r", "33095");
}
