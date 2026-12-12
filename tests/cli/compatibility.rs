//! Regression cases that require an isolated PostgreSQL service.
use super::support::Home;
use std::{env, fs, process::Command};

fn output(cmd: &mut Command) -> String {
    let result = cmd.output().unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    String::from_utf8(result.stdout).unwrap()
}
fn home(cfg: &str) -> Home {
    let h = Home::new();
    fs::write(h.0.join("fixtures/pgcli/config"),format!("[main]\nkeyring = False\nuse_local_timezone = False\ntiming = False\nlog_level = NONE\n{cfg}\n")).unwrap();
    h
}

#[test]
#[ignore = "scripts/check-postgres.sh"]
fn switch_keeps_service_and_uri_settings() {
    let h = Home::new();
    let app = output(h.cli(true).args(["-t", "-c", "SHOW application_name"]));
    assert_eq!(app.trim(), "pgterm");
    let service = h.0.join("services");
    fs::write(
        &service,
        "[lab]\ndbname=postgres\napplication_name=pgcli-test\n",
    )
    .unwrap();
    let check = [
        "-t",
        "-c",
        r"\c template1",
        "-c",
        "SELECT current_database(), current_setting('application_name')",
    ];
    let out = output(
        h.cli(true)
            .env("PGSERVICE", "lab")
            .env("PGSERVICEFILE", service)
            .args(check),
    );
    assert!(out.ends_with("template1  pgcli-test\n"), "{out}");
    let port = env::var("PGCLI_TEST_PORT").unwrap();
    let uri =
        format!("postgresql://postgres@127.0.0.1:{port}/postgres?application_name=through-uri");
    let out = output(h.cli(true).arg(uri).args(check));
    assert!(out.ends_with("template1  through-uri\n"), "{out}");
}

#[test]
#[ignore = "scripts/check-postgres.sh"]
fn row_limit_applies_to_queries_and_files_and_drains_the_connection() {
    let h = Home::new();
    let query = "SELECT generate_series(1,20000) AS n /* LIMIT 1 */";
    let out = output(
        h.cli(true)
            .args(["--row-limit", "2", "-t", "-c", query, "-c", "SELECT 42"]),
    );
    assert_eq!(out, "The result was limited to 2 rows\n1\n2\n42\n");
    fs::write(
        h.0.join("limit.sql"),
        "SELECT generate_series(1,4) AS n; SELECT generate_series(1,4) AS n LIMIT 3;",
    )
    .unwrap();
    let file = output(h.cli(true).args(["--row-limit", "2", "-f", "limit.sql"]));
    assert!(
        file.contains("SELECT 2\n") && file.ends_with("SELECT 3\n"),
        "{file}"
    );
    let out = output(h.cli(true).args([
        "--row-limit",
        "0",
        "-t",
        "-c",
        "SELECT generate_series(1,4)",
    ]));
    assert_eq!(out, "1\n2\n3\n4\n");
    // A server error in the discarded tail must still fail the command.
    let out = output(h.cli(true).args([
        "--row-limit",
        "2",
        "-c",
        "SELECT 1/(v-10000) FROM generate_series(1,10001) v",
        "-c",
        "SELECT 'continued_after_error'",
    ]));
    assert!(
        out.contains("division by zero") && !out.contains("continued_after_error"),
        "{out}"
    );
}

#[test]
#[ignore = "scripts/check-postgres.sh"]
fn cancelled_statement_stops_following_commands_by_default() {
    let h = Home::new();
    fs::write(h.0.join("after.sql"), "SELECT 'ran file';").unwrap();
    let out = output(h.cli(true).args([
        "-c",
        "UPDATE missing_table SET id=1; SELECT 'ran sql'",
        "-c",
        "SELECT 'ran command'",
        "-f",
        "after.sql",
    ]));
    assert!(
        out.contains("within a transaction") && !out.contains("ran "),
        "{out}"
    );

    let h = home("on_error = resume");
    let out = output(h.cli(true).args(["-c", "SELECT 1/0; SELECT 42;"]));
    assert!(
        out.contains("division by zero") && out.contains("42"),
        "{out}"
    );
}

#[test]
#[ignore = "scripts/check-postgres.sh"]
fn a_lost_transaction_never_continues_outside_it_even_with_resume() {
    let h = home("on_error = RESUME\nauto_retry_closed_connection = True");
    let out = output(h.cli(true).args([
        "-c",
        "BEGIN; SELECT pg_terminate_backend(pg_backend_pid()); SELECT 'unsafe_resume'",
        "-c",
        "SELECT 'next_unsafe_resume'",
    ]));
    assert!(
        out.contains("Reconnected!") && !out.contains("unsafe_resume"),
        "{out}"
    );
}

#[test]
#[ignore = "scripts/check-postgres.sh"]
fn hidden_queries_do_not_leak_in_error_context() {
    let h = home(
        "hide_named_query_text = True\n[named queries]\nbroken = SELECT /* private marker */ missing_private_column",
    );
    let out = output(h.cli(true).args([
        "--log-file",
        "capture",
        "-c",
        r"\o output",
        "-c",
        r"\n broken",
    ]));
    assert!(
        !out.contains("private marker") && !out.contains("missing_private_column"),
        "{out}"
    );
    for text in [
        fs::read_to_string(h.0.join("output")).unwrap(),
        fs::read_to_string(h.0.join("capture")).unwrap(),
    ] {
        assert!(
            text.contains("42703")
                && !text.contains("private marker")
                && !text.contains("missing_private_column"),
            "{text}"
        );
    }
}

#[test]
#[ignore = "scripts/check-postgres.sh"]
fn private_named_queries_keep_results_without_sql_in_both_files() {
    let h = home(
        "hide_named_query_text = True\n[named queries]\ntest = SELECT /* private marker */ 456 AS value",
    );
    output(h.cli(true).args([
        "--log-file",
        "capture",
        "-c",
        r"\o output",
        "-c",
        r"\n test",
        "-c",
        "SELECT 9 AS public",
    ]));
    for name in ["output", "capture"] {
        let text = fs::read_to_string(h.0.join(name)).unwrap();
        assert!(
            !text.contains("private marker")
                && !text.contains(r"\n test")
                && text.contains("456")
                && text.contains("SELECT 9 AS public"),
            "{text}"
        );
    }
}

#[test]
#[ignore = "scripts/check-postgres.sh"]
fn empty_editor_never_overwrites_a_named_query_or_executes_sql() {
    let h = home("[named queries]\ndemo = SELECT 100 AS number");
    let file = h.0.join("editor.sh");
    fs::write(&file, ": > \"$1\"\n").unwrap();
    let out = output(
        h.cli(true)
            .env("PSQL_EDITOR", format!("/bin/sh {}", file.display()))
            .args(["-c", r"\ne demo", "-c", r"\np demo"]),
    );
    assert!(
        out.contains("empty query, not saved") && out.contains("SELECT 100 AS number"),
        "{out}"
    );
    fs::write(&file, "printf 'SELECT 900 + 9;' > \"$1\"\n").unwrap();
    let out = output(
        h.cli(true)
            .env("PSQL_EDITOR", format!("/bin/sh {}", file.display()))
            .args(["-c", r"\e"]),
    );
    assert!(!out.contains("909") && !out.contains("SELECT 1\n"), "{out}");
}

#[test]
#[ignore = "scripts/check-postgres.sh"]
fn diagnostics_are_separate_from_query_capture_and_do_not_log_secrets() {
    let h = Home::new();
    let file = h.0.join("fixtures/pgcli/config");
    fs::write(&file,"[main]\nkeyring = False\ntiming = False\nuse_local_timezone = False\nlog_level = DEBUG\nlog_file = logs/diag.log\n").unwrap();
    output(
        h.cli(true)
            .args(["-c", "SELECT 'private_marker'", "-c", "SELECT 1/0"]),
    );
    let text = fs::read_to_string(h.0.join("logs/diag.log")).unwrap();
    assert!(
        text.contains("DEBUG") && text.contains("22012") && !text.contains("private_marker"),
        "{text}"
    );
}

#[test]
fn shell_options_and_service_completion_do_not_connect() {
    let h = Home::new();
    let services = h.0.join("profiles");
    fs::write(
        &services,
        "[sales team]\npassword=not_for_output\n[other]\n",
    )
    .unwrap();
    let out = output(h.cli(false).env("PGSERVICEFILE", services).args([
        "--_complete",
        "pgterm",
        "service=s",
    ]));
    assert_eq!(out, "service=sales team\n");
    let options = output(h.cli(false).args(["--_complete", "pgterm", "--row"]));
    assert_eq!(options, "--row-limit\n");
    let bash = output(h.cli(false).args(["--completions", "bash"]));
    assert!(bash.contains("complete -F _pgterm pgterm") && !bash.contains("psql"));
    let script = h.0.join("completion.bash");
    fs::write(&script, bash).unwrap();
    let result = output(Command::new("/bin/bash")
        .env_clear()
        .arg("-c")
        .arg(r#"source "$1" && complete -p pgterm && COMP_WORDS=("$2" --row) && COMP_CWORD=1 && _pgterm && printf '%s' "${COMPREPLY[0]}""#)
        .arg("completion-test")
        .arg(script)
        .arg(env!("CARGO_BIN_EXE_pgterm")));
    assert!(result.ends_with("--row-limit"), "{result}");
}

#[test]
#[ignore = "scripts/check-postgres.sh"]
fn shell_candidates_from_the_database() {
    let h = Home::new();
    for previous in ["-U", "-d"] {
        let result = output(h.cli(true).args(["--_complete", previous, "post"]));
        assert!(result.lines().any(|s| s == "postgres"), "{result}");
    }
}

#[test]
#[ignore = "scripts/check-postgres.sh"]
fn typed_arrays_numbers_and_error_details() {
    let h = home("verbose_errors = True");
    let query = "SELECT ARRAY['a,b','hello world',NULL] AS a, ARRAY[true,null,false] AS b, ARRAY[[1,2],[3,4]] AS c";
    let out = output(h.cli(true).args(["-t", "-c", query]));
    assert_eq!(
        out,
        "['a,b', 'hello world', None]  [True, None, False]  [[1, 2], [3, 4]]\n"
    );
    let json = output(h.cli(true).args(["-c", r"\T jsonl", "-c", query]));
    assert!(
        json.contains(
            r#"{"a":["a,b","hello world",null],"b":[true,null,false],"c":[[1,2],[3,4]]}"#
        ),
        "{json}"
    );
    let verbose = output(h.cli(true).args(["-c", "select 1/0"]));
    assert!(
        verbose.contains("Severity (non-localized): ERROR")
            && verbose.contains("Line: ")
            && verbose.contains("Routine: "),
        "{verbose}"
    );
    let h = home("[data_formats]\ndecimal = 08d\nfloat = .1%");
    let out =
        output(
            h.cli(true)
                .args(["-t", "-c", "select 1234567 as n, 42.035::float8 as price"]),
        );
    assert_eq!(out, "01234567  4203.5%\n");
    let h = home("max_field_width = -5");
    assert_eq!(
        output(h.cli(true).args(["-t", "-c", "SELECT 'abcdefg'"])),
        "ab...\n"
    );
}

#[test]
#[ignore = "scripts/check-postgres.sh"]
fn sql_export_quotes_schema_and_table_separately_and_can_be_replayed() {
    let h = Home::new();
    let out = output(h.cli(true).args([
        "-c", "CREATE SCHEMA cli_export; CREATE TABLE cli_export.items AS SELECT 3 AS n, 'x''y'::text AS tag",
        "-c", r"\T sql-insert", "-c", "SELECT * FROM cli_export.items",
    ]));
    let start = out.find("INSERT INTO \"cli_export\".\"items\"").unwrap();
    let sql = out[start..].split_once(';').unwrap().0;
    let count = output(h.cli(true).args([
        "-t",
        "-c",
        sql,
        "-c",
        "SELECT count(*) FROM cli_export.items WHERE n=3 AND tag='x''y'",
    ]));
    assert_eq!(count.trim(), "2");
}

#[test]
#[ignore = "scripts/check-postgres.sh"]
fn lists_operators_and_filters_verbose_extensions() {
    let h = home("");
    let names = output(h.cli(true).args(["-c", r"\do pg_catalog.+"]));
    assert!(
        names.contains("Left arg type")
            && names.contains("integer")
            && names.contains("pg_catalog"),
        "{names}"
    );
    let verbose = output(h.cli(true).args(["-c", r"\doS+ ||"]));
    assert!(
        verbose.contains("Function") && verbose.contains("textcat"),
        "{verbose}"
    );
    let times = output(h.cli(true).args(["-c", r#"\do pg_catalog."*""#]));
    assert!(
        times.contains("integer") && !times.contains("textcat"),
        "{times}"
    );
    let extension = output(h.cli(true).args(["-c", r"\dx+ plpg*"]));
    assert!(
        extension.contains("Objects in extension \"plpgsql\""),
        "{extension}"
    );
    let missing = output(h.cli(true).args(["-c", r"\dx+ no_such_extension"]));
    assert!(missing.contains("Did not find any extension"), "{missing}");
}

#[test]
fn pgterm_prefers_its_own_directory_and_falls_back_to_existing_pgcli_settings() {
    let h = Home::new();
    let list = || output(h.cli(false).env_remove("PGCLIRC").arg("--list-dsn"));
    assert!(list().contains("local_test"));
    let dir = h.0.join("fixtures/pgterm");
    fs::create_dir(&dir).unwrap();
    fs::write(
        dir.join("config"),
        "[alias_dsn]\nnew_name = dbname=example\n",
    )
    .unwrap();
    assert_eq!(list(), "new_name : dbname=example\n");
    assert!(output(h.cli(false).arg("--list-dsn")).contains("local_test"));
    let override_dsn = output(
        h.cli(false)
            .env("PGTERMRC", dir.join("config"))
            .arg("--list-dsn"),
    );
    assert_eq!(override_dsn, list());
}
