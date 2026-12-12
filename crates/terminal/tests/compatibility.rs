use pgterm_terminal::{
    ConnectionInfo, DEFAULT_PROMPT, MultilineMode, Transaction, enter_submits, sql_is_complete,
};

#[test]
fn completion_of_multiline_sql_matches_python() {
    let cases: Vec<(String, bool)> = serde_json::from_str(include_str!("complete.json")).unwrap();
    for (sql, expected) in cases {
        assert_eq!(sql_is_complete(&sql), expected, "{sql:?}");
    }
}

#[test]
fn enter_in_each_mode() {
    for text in [
        "",
        "  ",
        ":q",
        " quit ",
        "exit",
        r"\dt",
        r"select 1\G",
        r"select 1\e",
        "select 1; -- note",
    ] {
        assert!(enter_submits(text, true, MultilineMode::Psql), "{text:?}");
        assert!(!enter_submits(text, true, MultilineMode::Safe), "{text:?}");
    }
    for text in ["select 1", "EXIT", "quit now", "select $$;"] {
        assert!(!enter_submits(text, true, MultilineMode::Psql), "{text:?}");
        assert!(enter_submits(text, false, MultilineMode::Safe), "{text:?}");
    }
}

#[test]
fn prompt_placeholders() {
    let mut info = ConnectionInfo {
        user: "alice".into(),
        host: "dev.internal,other".into(),
        database: "demo".into(),
        pid: Some(42),
        local_time: "12/10/26 15:00:00".into(),
        superuser: true,
        transaction: Transaction::Failed,
        ..Default::default()
    };
    assert_eq!(info.prompt(DEFAULT_PROMPT, None), "alice@dev:demo> ");
    assert_eq!(
        info.prompt(r"\# \T \i \p \H \t\n", None),
        "# ! 42 5432 dev.internal,other 12/10/26 15:00:00\n"
    );
    info.dsn_alias = "test".into();
    info.service = "svc".into();
    assert_eq!(
        info.prompt(DEFAULT_PROMPT, Some(r"\dsn_alias@\service")),
        "test@svc"
    );
    info.host = "127.0.0.9".into();
    assert_eq!(info.prompt(r"\h", None), "127.0.0.9");
    info.user = "a_name_over_thirty_characters_long".into();
    assert_eq!(info.prompt(DEFAULT_PROMPT, None), "demo> ");
    assert_eq!(
        info.prompt(r"\x1b[31m\u", None),
        format!("\x1b[31m{}", info.user)
    );
}
