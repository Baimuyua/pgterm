//! Exercise the native editor without connecting to any database.
use pgterm_terminal::{ConnectionInfo, Editor, Input, MultilineMode, Settings};
use std::io;

fn main() -> io::Result<()> {
    let settings = Settings {
        prompt: "pgterm> ".into(),
        multiline: true,
        wider_completion_menu: std::env::args().any(|arg| arg == "--wide"),
        min_num_menu_lines: std::env::var("PGCLI_DEMO_MENU_LINES")
            .ok()
            .and_then(|value| value.parse().ok())
            .unwrap_or(4),
        multiline_mode: if std::env::args().any(|arg| arg == "--safe") {
            MultilineMode::Safe
        } else {
            MultilineMode::Psql
        },
        history_file: std::env::var_os("PGCLI_DEMO_HISTORY").map(Into::into),
        ..Settings::default()
    };
    let mut editor = Editor::new(settings)?;
    if let Ok(sql) = std::env::var("PGCLI_DEMO_BUFFER") {
        editor.set_buffer(sql);
    }
    loop {
        match editor.read(&ConnectionInfo::default(), false)? {
            Input::Submitted(sql) if matches!(sql.trim(), r"\q" | "quit" | "exit" | ":q") => break,
            Input::Submitted(sql) => println!("input = {sql:?}"),
            Input::Interrupted => continue,
            Input::End => break,
        }
    }
    Ok(())
}
