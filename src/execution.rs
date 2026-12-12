use crate::output::Table;
use pgterm_sql_analysis::lexer::{Kind, tokens};
use pgterm_terminal::Transaction;
use postgres::{
    Client, SimpleQueryMessage,
    error::{DbError, ErrorPosition},
};

/// SQL semicolons and line-oriented commands share the same input stream.
/// Tokens retain their span so split points inside quoted text cannot run.
pub fn commands(text: &str) -> Vec<&str> {
    let mut results = Vec::new();
    let mut start = 0;
    let mut depth = 0usize;
    let mut atomic_depth = 0usize;
    let mut atomic_body = false;
    let mut begin = false;
    for token in tokens(text) {
        if token.start < start {
            continue;
        }
        let leading = || text[start..token.start].trim_start().is_empty();
        let meta = !matches!(
            token.kind,
            Kind::String | Kind::Comment | Kind::Hint | Kind::QuotedIdentifier
        ) && token.text.starts_with('\\');
        if meta && (leading() || token.is(r"\watch") || token.is(r"\G") || token.is(r"\g")) {
            let end = text[token.start..]
                .find('\n')
                .map_or(text.len(), |e| token.start + e);
            push_command(&mut results, &text[start..end]);
            start = (end + 1).min(text.len());
        } else if token.text == "(" {
            depth += 1;
        } else if token.text == ")" {
            depth = depth.saturating_sub(1);
        } else if depth == 0 && token.text == ";" && atomic_depth == 0 {
            push_command(&mut results, &text[start..token.end]);
            start = token.end;
            atomic_body = false;
            begin = false;
        } else if depth == 0 && token.kind == Kind::Word {
            if leading()
                && token
                    .text
                    .get(..6)
                    .is_some_and(|s| s.eq_ignore_ascii_case("CREATE"))
            {
                atomic_body = true;
            }
            if atomic_body {
                if token.is("ATOMIC") && begin {
                    atomic_depth += 1;
                } else if atomic_depth != 0 {
                    if token.is("END") {
                        atomic_depth = atomic_depth.saturating_sub(1);
                    } else if token.is("CASE") {
                        atomic_depth += 1;
                    }
                }
                begin = token.is("BEGIN");
            }
        }
    }
    push_command(&mut results, &text[start..]);
    results
}

fn push_command<'a>(result: &mut Vec<&'a str>, command: &'a str) {
    let command = command.trim();
    if !command.is_empty() {
        result.push(command);
    }
}

pub fn strip_leading_comments(sql: &str) -> &str {
    let start = tokens(sql)
        .find(|t| !matches!(t.kind, Kind::Comment | Kind::Whitespace))
        .map_or(sql.len(), |t| t.start);
    &sql[start..]
}

pub fn editor_suffix(sql: &str) -> Option<&str> {
    let sql = sql.trim_end();
    if !sql.ends_with(r"\e") {
        return None;
    }
    let token = tokens(sql).last()?;
    if token.text != r"\e" {
        return None;
    }
    let before = sql[..token.start].trim();
    (!before.is_empty() && !before.starts_with('\\')).then_some(before)
}

/// A disconnect during a write leaves its outcome unknown. Require explicit
/// confirmation for modifying statements and for SELECTs that invoke functions.
pub fn retryable(sql: &str) -> bool {
    let mut words =
        tokens(sql).filter(|t| !matches!(t.kind, Kind::Comment | Kind::Whitespace | Kind::Hint));
    let Some(first) = words.next() else {
        return false;
    };
    (first.is("SHOW") || first.is("SELECT"))
        && !words.any(|t| t.text == "(" || t.is("INTO") || t.is("FOR") || t.text == ";")
}

pub fn vertical_suffix(sql: &str) -> (&str, bool) {
    if !sql.contains('\\') {
        return (sql, false);
    }
    let token = tokens(sql)
        .filter(|t| !matches!(t.kind, Kind::Whitespace | Kind::Comment))
        .last();
    match token {
        Some(t) if t.text == r"\G" => (sql[..t.start].trim_end(), true),
        Some(t) if t.text == r"\g" => (sql[..t.start].trim_end(), false),
        _ => (sql, false),
    }
}

/// Match the original SELECT-only row cap. Quoted text and comments cannot
/// opt out of the limit. Never change the query sent to PostgreSQL.
pub fn select_limit(sql: &str, limit: usize) -> Option<usize> {
    if limit == 0 {
        return None;
    }
    let mut parts =
        tokens(sql).filter(|t| !matches!(t.kind, Kind::Whitespace | Kind::Comment | Kind::Hint));
    if !parts.next()?.is("SELECT") {
        return None;
    }
    (!parts.any(|t| t.kind == Kind::Word && t.is("LIMIT"))).then_some(limit)
}

pub fn query(
    client: &mut Client,
    sql: &str,
    status: &mut Transaction,
) -> Result<Vec<Table>, postgres::Error> {
    query_limited(client, sql, status, None)
}

fn decode_row(row: &postgres::SimpleQueryRow) -> Result<Vec<Option<String>>, postgres::Error> {
    row.columns()
        .iter()
        .enumerate()
        .map(|(i, col)| {
            row.try_get(i)
                .map(|cell| cell.map(|s| display_value(s, col.type_oid())))
        })
        .collect()
}

pub fn query_limited(
    client: &mut Client,
    sql: &str,
    status: &mut Transaction,
    limit: Option<usize>,
) -> Result<Vec<Table>, postgres::Error> {
    let stream = match tokio_postgres::with_simple_query_rows(limit, decode_row, || {
        client.simple_query(sql)
    }) {
        Ok(stream) => stream,
        Err(error) => {
            if client.is_closed() {
                *status = Transaction::Disconnected;
            } else if *status == Transaction::Active {
                *status = Transaction::Failed;
            }
            return Err(error);
        }
    };
    let mut results = Vec::new();
    let mut current = Table::default();
    for message in stream {
        match message {
            SimpleQueryMessage::RowDescription(columns) => {
                current.headers = columns.iter().map(|c| c.name().to_owned()).collect();
                current.types = columns.iter().map(|c| c.type_oid()).collect();
            }
            SimpleQueryMessage::TextRows(rows) => current.rows = rows,
            SimpleQueryMessage::Row(row) => current.rows.push(decode_row(&row)?),
            SimpleQueryMessage::CommandTag(tag, _) => {
                current.status = tag;
                results.push(std::mem::take(&mut current));
            }
            SimpleQueryMessage::TransactionStatus(state) => {
                *status = match state {
                    b'T' => Transaction::Active,
                    b'E' => Transaction::Failed,
                    _ => Transaction::Idle,
                };
            }
            _ => (),
        }
    }
    if !current.headers.is_empty() {
        results.push(current);
    }
    Ok(results)
}

fn display_value(s: &str, oid: u32) -> String {
    match (oid, s) {
        (16, "t") => "True".into(),
        (16, "f") => "False".into(),
        _ => s.to_owned(),
    }
}

pub fn render_error(error: &postgres::Error, sql: &str, verbose: bool) -> String {
    let Some(diagnostic) = error.as_db_error() else {
        let mut error = error as &dyn std::error::Error;
        let mut text = error.to_string();
        while let Some(source) = error.source() {
            text.push_str(&format!(": {source}"));
            error = source;
        }
        return text;
    };
    if verbose {
        return verbose_error(diagnostic);
    }
    let mut text = diagnostic.message().to_owned();
    if let Some(ErrorPosition::Original(position)) = diagnostic.position() {
        let offset = sql
            .char_indices()
            .nth(position.saturating_sub(1) as usize)
            .map_or(sql.len(), |(i, _)| i);
        let before = &sql[..offset];
        let line = before.bytes().filter(|b| *b == b'\n').count() + 1;
        let start = before.rfind('\n').map_or(0, |i| i + 1);
        let end = sql[offset..].find('\n').map_or(sql.len(), |i| offset + i);
        let prefix = format!("LINE {line}: ");
        let offset = unicode_width::UnicodeWidthStr::width(&sql[start..offset]) + prefix.len();
        text.push_str(&format!(
            "\n{prefix}{}\n{}^",
            &sql[start..end],
            " ".repeat(offset)
        ));
    }
    for (label, detail) in [
        ("DETAIL", diagnostic.detail()),
        ("HINT", diagnostic.hint()),
        ("CONTEXT", diagnostic.where_()),
    ] {
        if let Some(detail) = detail {
            text.push_str(&format!("\n{label}: {detail}"));
        }
    }
    text
}

fn verbose_error(e: &DbError) -> String {
    let mut report = vec![format!("Severity: {}", e.severity())];
    if let Some(severity) = e.parsed_severity() {
        report.push(format!("Severity (non-localized): {severity}"));
    }
    report.push(format!("SQLSTATE code: {}", e.code().code()));
    report.push(format!("Message: {}", e.message()));
    if let Some(detail) = e.detail() {
        report.push(format!("Detail: {detail}"));
    }
    if let Some(hint) = e.hint() {
        report.push(format!("Hint: {hint}"));
    }
    match e.position() {
        Some(ErrorPosition::Original(position)) => report.push(format!("Position: {position}")),
        Some(ErrorPosition::Internal { position, query }) => {
            report.push(format!("Internal position: {position}"));
            report.push(format!("Internal query: {query}"));
        }
        _ => (),
    }
    for (label, field) in [
        ("Where", e.where_()),
        ("Schema name", e.schema()),
        ("Table name", e.table()),
        ("Column name", e.column()),
        ("Data type name", e.datatype()),
        ("Constraint name", e.constraint()),
        ("File", e.file()),
    ] {
        if let Some(field) = field {
            report.push(format!("{label}: {field}"));
        }
    }
    if let Some(line) = e.line() {
        report.push(format!("Line: {line}"));
    }
    if let Some(routine) = e.routine() {
        report.push(format!("Routine: {routine}"));
    }
    report.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retry_is_conservative_when_the_server_may_have_executed_a_statement() {
        assert!(retryable("SELECT 42 FROM data"));
        assert!(retryable("SHOW server_version"));
        for statement in [
            "INSERT INTO items VALUES (1)",
            "UPDATE items SET paid = true",
            "WITH d AS (DELETE FROM x RETURNING *) SELECT * FROM d",
            "SELECT nextval('seq')",
            "SELECT * FROM data FOR UPDATE",
            "SELECT * INTO another FROM data",
            "SELECT 1; DELETE FROM data",
            "SHOW ALL; DELETE FROM data",
        ] {
            assert!(!retryable(statement), "{statement}");
        }
    }

    #[test]
    fn row_limit_uses_sql_tokens() {
        for text in [
            "SELECT 1 LIMIT 100",
            "SELECT 1 lImIt\n10",
            "UPDATE t SET x = 1 RETURNING x",
        ] {
            assert_eq!(select_limit(text, 2), None);
        }
        assert_eq!(
            select_limit("SELECT 'LIMIT 1' /* LIMIT */ -- LIMIT", 2),
            Some(2)
        );
        assert_eq!(select_limit("SELECT 1", 0), None);
    }

    #[test]
    fn suffix_and_comment_detection_respect_sql_boundaries() {
        let sql = " -- 注释\n/* 第二行 */ SELECT '上海🙂'";
        assert_eq!(strip_leading_comments(sql), "SELECT '上海🙂'");
        assert_eq!(strip_leading_comments(" -- only a comment"), "");
        assert_eq!(vertical_suffix(r"SELECT 1 \G -- 说明"), ("SELECT 1", true));
        assert_eq!(vertical_suffix(r"SELECT 1 \g"), ("SELECT 1", false));
        for text in [
            r"SELECT '\G'",
            r"SELECT 1 -- \G",
            r"SELECT $$\g$$",
            "SELECT 1",
        ] {
            assert_eq!(vertical_suffix(text), (text, false));
        }
    }

    #[test]
    fn splits_mixed_sql_without_splitting_literals_and_meta_lines() {
        assert_eq!(
            commands("SELECT ';';\n\\echo test\nselect $$x;y$$;"),
            ["SELECT ';';", "\\echo test", "select $$x;y$$;"]
        );
        assert_eq!(commands("CREATE FUNCTION f() RETURNS int LANGUAGE sql BEGIN ATOMIC SELECT 1; END;\nSELECT 2;").len(), 2);
    }
}
