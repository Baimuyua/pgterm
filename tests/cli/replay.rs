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

fn replay(postgres: bool) -> usize {
    let mut count = 0;
    for line in include_str!("fixtures/cases.jsonl").lines() {
        let case: Case = serde_json::from_str(line).unwrap();
        if case.postgres != postgres {
            continue;
        }
        let home = Home::new();
        let out = home.cli(postgres).args(case.args).output().unwrap();
        let expected = case.stdout.replace("@VERSION@", env!("CARGO_PKG_VERSION"));
        assert_eq!(out.status.code(), Some(case.code), "{}", case.name);
        assert_eq!(
            String::from_utf8(out.stdout).unwrap(),
            expected,
            "{} stdout",
            case.name
        );
        assert_eq!(
            String::from_utf8(out.stderr).unwrap(),
            case.stderr,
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
