use pgterm_completion::Completer;
use std::{env, fs};
#[test]
fn refresh_replaces_removed_casing_entries() {
    let path = env::temp_dir().join(format!("pgcli-case-{}.txt", std::process::id()));
    fs::write(&path, "UserName\n").unwrap();
    let complete = Completer::default();
    complete.reload_casing(&path).unwrap();
    assert_eq!(complete.case("username"), "UserName");
    fs::write(&path, "OtherName\n").unwrap();
    complete.reload_casing(&path).unwrap();
    assert_eq!(complete.case("username"), "username");
    assert_eq!(complete.case("othername"), "OtherName");
    fs::remove_file(&path).unwrap();
    complete.reload_casing(&path).unwrap();
    assert_eq!(complete.case("othername"), "othername");
}
