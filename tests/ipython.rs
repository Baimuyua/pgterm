//! Host interoperability is opt-in. The executable and all normal tests run
//! without a Python interpreter or an importable pgterm module.
#![cfg(unix)]
#[path = "cli/support.rs"]
mod support;
#[path = "support/terminal.rs"]
mod terminal;

use std::{env, fs, process::Command};

#[test]
#[ignore = "set PGCLI_TEST_IPYTHON and run scripts/check-postgres.sh"]
fn magic_reuses_one_session_and_never_executes_a_query_twice() {
    let h = support::Home::new();
    let cli = h.cli(true);
    let mut app = Command::new(env::var_os("PGCLI_TEST_IPYTHON").unwrap());
    fs::write(h.0.join("fixtures/pgcli/config"), "[main]\nkeyring=False\nuse_local_timezone=False\nlog_level=NONE\ntiming=False\nmulti_line=False\nshow_bottom_toolbar=False\nprompt=AUDIT> \nalways_use_single_connection=True\n").unwrap();
    // Run the real IPython loader and ipython-sql. A temporary sequence is
    // unique to the Rust session and detects both replay and reconnection.
    let script = r#"
import os
shell = get_ipython()
shell.run_line_magic("load_ext", "pgterm.magic")
uri = "postgresql+psycopg2://postgres@127.0.0.1:%s/postgres" % os.environ["PGPORT"]
one = shell.run_line_magic("pgterm", uri)
assert one.keys == ["i", "flag", "n"] and one[0] == (1, True, None), repr(one)
print("FIRST_RESULT_OK")
two = shell.run_line_magic("pgcli", "")
assert two[0] == (2,), repr(two)
print("SECOND_RESULT_OK")
assert shell.run_line_magic("pgterm", "") is None
print("NO_STALE_RESULT")
"#;
    app.env_clear()
        .envs(cli.get_envs().map(|(k, v)| (k, v.unwrap())))
        .env("TERM", "xterm-256color")
        .env("PYTHONPATH", env::var_os("PGCLI_TEST_PYTHONPATH").unwrap())
        .current_dir(&h.0)
        .args(["--quick", "--no-banner", "-c", script]);
    let mut t = terminal::Terminal::spawn(&mut app, "AUDIT>");
    t.expect("CREATE TEMP SEQUENCE ipy_seq;\r", "CREATE SEQUENCE");
    t.expect(
        "SELECT nextval('ipy_seq') AS i, TRUE AS flag, NULL AS n;\r",
        "SELECT 1\r\n",
    );
    t.expect("\\q\r", "FIRST_RESULT_OK");
    t.expect("", "AUDIT>");
    t.expect("SELECT nextval('ipy_seq');\r", "SELECT 1\r\n");
    t.expect("\\q\r", "SECOND_RESULT_OK");
    t.expect("", "AUDIT>");
    t.expect("SELECT 1/0;\r", "division by zero");
    t.expect("\\q\r", "NO_STALE_RESULT");
}
