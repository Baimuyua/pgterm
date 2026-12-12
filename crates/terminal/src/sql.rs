//! Input submission rules for the editor.

pub(crate) use pgterm_sql_analysis::lexer::{Kind, tokens};

fn space(c: char) -> bool {
    c.is_whitespace() || ('\u{1c}'..='\u{1f}').contains(&c)
}

/// Original pgbuffer semantics: a trailing semicolon after stripping ordinary
/// comments, with no unclosed single quote or dollar-quoted body.
pub fn sql_is_complete(sql: &str) -> bool {
    let mut semicolon = false;
    for token in tokens(sql) {
        if token.is_unclosed_quote() {
            return false;
        }
        if !matches!(token.kind, Kind::Whitespace | Kind::Comment) {
            semicolon = token.text.trim_end_matches(space).ends_with(';');
        }
    }
    semicolon
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MultilineMode {
    #[default]
    Psql,
    Safe,
}

pub fn enter_submits(text: &str, multiline: bool, mode: MultilineMode) -> bool {
    if !multiline {
        return true;
    }
    if mode == MultilineMode::Safe {
        return false;
    }
    let text = text.trim_matches(space);
    matches!(text, "" | "exit" | "quit" | ":q")
        || text.starts_with('\\')
        || text.ends_with(r"\e")
        || text.ends_with(r"\G")
        || sql_is_complete(text)
}
