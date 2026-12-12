//! Exercise the native editor without connecting to any database.
use pgcli_terminal::{ConnectionInfo, Editor, Input, MultilineMode, Settings};
use std::io;

fn main() -> io::Result<()> {
    let settings = Settings {
        prompt: "pgcli> ".into(),
        multiline: true,
        multiline_mode: if std::env::args().any(|arg| arg == "--safe") {
            MultilineMode::Safe
        } else {
            MultilineMode::Psql
        },
        history_file: std::env::var_os("PGCLI_DEMO_HISTORY").map(Into::into),
        ..Settings::default()
    };
    let mut editor = Editor::new(settings)?;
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
