use super::support::Home;
use serde::Deserialize;

#[derive(Deserialize)]
struct Case {
    name: String,
    postgres: bool,
    args: Vec<String>,
    code: i32,
    stdout: String,
    stderr: String,
}

// Keep the recorded pgcli output intact. Only change the executable name
// in the usage banner, help hint and version option description.
fn branded(output: &str) -> String {
    output
        .replace("Usage: pgcli [OPTIONS]", "Usage: pgterm [OPTIONS]")
        .replace("Try 'pgcli --help'", "Try 'pgterm --help'")
        .replace("Version of pgcli.", "Version of pgterm.")
}

fn replay(postgres: bool) -> usize {
    let mut count = 0;
    for line in include_str!("fixtures/cases.jsonl").lines() {
        let case: Case = serde_json::from_str(line).unwrap();
        if case.postgres != postgres {
            continue;
        }
        let home = Home::new();
        let out = home.cli(postgres).args(case.args).output().unwrap();
        let expected = branded(&case.stdout).replace("@VERSION@", env!("CARGO_PKG_VERSION"));
        assert_eq!(out.status.code(), Some(case.code), "{}", case.name);
        assert_eq!(
            String::from_utf8(out.stdout).unwrap(),
            expected,
            "{} stdout",
            case.name
        );
        assert_eq!(
            String::from_utf8(out.stderr).unwrap(),
            branded(&case.stderr),
            "{} stderr",
            case.name
        );
        count += 1;
    }
    count
}

#[test]
fn offline_commands() {
    assert_eq!(replay(false), 84);
}

#[test]
#[ignore = "use scripts/check-postgres.sh with a disposable local PostgreSQL instance"]
fn database_commands() {
    assert_eq!(replay(true), 88);
}
