//! pgterm's client-side commands, kept separate from the session and renderer.
#![forbid(unsafe_code)]

mod catalog;
mod command;
mod copy;
mod describe;
mod named;
mod operators;
mod settings;

pub use command::{Command, commands, help, parse, watch};
pub use named::{NamedAction, named};
use postgres::Client;
pub use settings::{Pager, Settings};

#[derive(Default, Debug, Clone, PartialEq, Eq)]
pub struct Output {
    pub title: String,
    pub headers: Vec<String>,
    pub rows: Vec<Vec<Option<String>>>,
    pub status: String,
}

impl Output {
    pub fn message(status: impl Into<String>) -> Self {
        Self {
            status: status.into(),
            ..Self::default()
        }
    }
    fn table(headers: &[&str], rows: impl IntoIterator<Item = Vec<String>>) -> Self {
        Self {
            headers: headers.iter().map(|h| (*h).to_owned()).collect(),
            rows: rows
                .into_iter()
                .map(|row| row.into_iter().map(Some).collect())
                .collect(),
            ..Self::default()
        }
    }
}

/// Handles result-producing commands. A None result delegates to the host's
/// session, file, or terminal logic. No arbitrary SQL is executed on a miss.
pub fn execute(client: &mut Client, cmd: &Command) -> Result<Option<Vec<Output>>, String> {
    match cmd.name {
        r"\?" | r"\h" => Ok(Some(vec![help(cmd)?])),
        r"\copy" => copy::run(client, &cmd.pattern).map(|out| Some(vec![out])),
        r"\d" if !cmd.pattern.is_empty() => describe::run(client, cmd).map(Some),
        r"\do" | r"\doS" => operators::list(client, cmd).map(|out| Some(vec![out])),
        _ => catalog::run(client, cmd),
    }
}
