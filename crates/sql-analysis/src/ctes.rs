//! Common table expressions and the scope visible at a completion cursor.
use crate::lexer::{Kind, Token, closing_paren, first_statement, tokenize};
use crate::meta::{ColumnMetadata, TableMetadata};
use crate::tables::{identifier, significant};
use crate::utils::unquote;
use serde::Serialize;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct TableExpression {
    pub name: String,
    pub columns: Vec<String>,
    /// Half-open character offsets, including the parentheses.
    pub start: usize,
    pub stop: usize,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct IsolatedQuery {
    pub full_text: String,
    pub text_before_cursor: String,
    pub local_tables: Vec<TableMetadata>,
    /// Python returns a list inside a CTE, and a tuple outside it.
    #[serde(skip)]
    pub cursor_in_cte: bool,
}

fn column_name<'a>(expr: &[Token<'a>]) -> Option<&'a str> {
    let last = expr.last()?;
    if expr.len() == 1 {
        return identifier(last).then(|| unquote(last.text));
    }
    let previous = expr[expr.len() - 2];
    if previous.is("AS")
        && (matches!(
            last.kind,
            Kind::Word | Kind::QuotedIdentifier | Kind::String
        ))
        || (identifier(last)
            && previous.end < last.start
            && !previous.token_type().starts_with("Operator")
            && !matches!(previous.text, "::" | "."))
    {
        return Some(unquote(last.text));
    }
    let name_end = expr.iter().position(|t| t.is("::")).unwrap_or(expr.len());
    let mut parts = expr[..name_end].iter();
    let mut name = parts.next().filter(|t| identifier(t))?;
    while let Some(dot) = parts.next() {
        if !dot.is(".") {
            return None;
        }
        name = parts
            .next()
            .filter(|t| t.is("*") || matches!(t.kind, Kind::Word | Kind::QuotedIdentifier))?;
    }
    Some(unquote(name.text))
}

fn projection(tokens: &[Token<'_>], parenthesized: bool) -> Result<Vec<String>, String> {
    let Some(first) = tokens.iter().position(Token::is_dml) else {
        return Ok(Vec::new());
    };
    let dml = tokens[first];
    let mut index = first + 1;
    if ["INSERT", "UPDATE", "DELETE"]
        .iter()
        .any(|kind| dml.is(kind))
    {
        // The Python helper passes a nonzero token index as the class argument
        // to token_next_by for nested DML. suggest_type catches this TypeError.
        if parenthesized || first > 0 {
            return Err(
                "TypeError: isinstance() arg 2 must be a type, a tuple of types, or a union".into(),
            );
        }
        let Some(returning) = tokens.iter().position(|t| t.is("RETURNING")) else {
            return Ok(Vec::new());
        };
        index = returning + 1;
    } else if !dml.is("SELECT") {
        return Ok(Vec::new());
    }
    let mut columns = Vec::new();
    let mut start = index;
    let mut cases = 0;
    while let Some(t) = tokens.get(index) {
        if t.is("(")
            && let Some(close) = closing_paren(tokens, index)
        {
            index = close + 1;
            continue;
        }
        if t.is("CASE") {
            cases += 1;
        } else if t.is("END") && cases > 0 {
            cases -= 1;
        } else if cases == 0 {
            if t.is(",") {
                // An unaliased builtin type interrupts a sqlparse IdentifierList.
                if index == start + 1 && tokens[start].token_type() == "Name.Builtin" {
                    break;
                }
                if let Some(col) = column_name(&tokens[start..index]) {
                    columns.push(col.to_owned());
                }
                start = index + 1;
            } else if matches!(t.text, ")" | ";")
                || (t.is_keyword()
                    && !t.is("AS")
                    && !t.is("OVER")
                    && !tokens[index - 1].is(".")
                    && !tokens[index - 1].is("AS")
                    && !(tokens.get(index + 1).is_some_and(|next| next.is(","))
                        && t.token_type() == "Keyword"))
            {
                break;
            }
        }
        index += 1;
    }
    if let Some(col) = column_name(&tokens[start..index]) {
        columns.push(col.to_owned());
    }
    Ok(columns)
}

/// Parse a statement or the text of the Python Parenthesis object passed by its caller.
pub fn extract_column_names(sql: &str) -> Result<Vec<String>, String> {
    let tokens = significant(first_statement(&tokenize(sql)));
    if tokens.first().is_some_and(|t| t.is("("))
        && let Some(end) = closing_paren(&tokens, 0)
    {
        return projection(&tokens[1..end], true);
    }
    projection(&tokens, false)
}

pub fn extract_ctes(sql: &str) -> Result<(Vec<TableExpression>, String), String> {
    if sql.trim_matches(crate::lexer::is_space).is_empty() {
        return Err("IndexError: tuple index out of range".into());
    }
    let raw = tokenize(sql);
    let statement = first_statement(&raw);
    let stop = statement.last().map_or(0, |t| t.end);
    let tokens = significant(statement);
    if !tokens.first().is_some_and(|t| t.is("WITH")) {
        return Ok((Vec::new(), sql.to_owned()));
    }
    let mut ctes = Vec::new();
    let mut index = 1;
    let mut consumed = stop;
    let (mut prev_byte, mut prev_char) = (0, 0);
    while let Some(name) = tokens.get(index) {
        consumed = name.end;
        if !identifier(name) {
            break;
        }
        index += 1;
        // An optional list of output columns belongs to the CTE name.
        if tokens.get(index).is_some_and(|t| t.is("("))
            && let Some(end) = closing_paren(&tokens, index)
        {
            consumed = tokens[end].end;
            index = end + 1;
        }
        if !tokens.get(index).is_some_and(|t| t.is("AS")) {
            if let Some(alias) = tokens.get(index).filter(|t| identifier(t)) {
                consumed = alias.end;
            }
            break;
        }
        index += 1;
        let Some(open) = tokens.get(index) else { break };
        consumed = open.end;
        if !open.is("(") {
            break;
        }
        let Some(end) = closing_paren(&tokens, index) else {
            // A partial word directly attached to the opening paren is
            // grouped with the identifier until it becomes a DML token.
            if let Some(partial) = tokens
                .get(index + 1)
                .filter(|t| identifier(t) && t.start == open.end)
            {
                consumed = partial.end;
            }
            break;
        };
        consumed = tokens[end].end;
        let start = prev_char + sql[prev_byte..open.start].chars().count();
        let stop = start + sql[open.start..consumed].chars().count();
        prev_byte = consumed;
        prev_char = stop;
        ctes.push(TableExpression {
            name: unquote(name.text).to_owned(),
            columns: projection(&tokens[index + 1..end], true)?,
            start,
            stop,
        });
        index = end + 1;
        if !tokens.get(index).is_some_and(|t| t.is(",")) {
            // A not-yet-complete SELECT is grouped as an implicit alias.
            if let Some(alias) = tokens.get(index).filter(|t| identifier(t)) {
                consumed = alias.end;
            }
            break;
        }
        index += 1;
    }
    Ok((ctes, sql[consumed..stop].to_owned()))
}

fn byte_index(s: &str, pos: usize) -> usize {
    s.char_indices().nth(pos).map_or(s.len(), |(i, _)| i)
}

pub fn isolate_query_ctes(
    full_text: &str,
    text_before_cursor: &str,
) -> Result<IsolatedQuery, String> {
    let mut local_tables = Vec::new();
    if !full_text.trim_matches(crate::lexer::is_space).is_empty() {
        let (ctes, _) = extract_ctes(full_text)?;
        let position = text_before_cursor.chars().count();
        let mut start = 0;
        let mut end = None;
        for cte in ctes {
            if cte.start < position && position < cte.stop {
                start = cte.start;
                end = Some(cte.stop);
                break;
            }
            start = cte.stop;
            local_tables.push(TableMetadata {
                name: cte.name,
                columns: cte
                    .columns
                    .into_iter()
                    .map(|name| ColumnMetadata::new(name, None))
                    .collect(),
            });
        }
        if start != 0 {
            let start = byte_index(full_text, start);
            let cursor_in_cte = end.is_some();
            let end = end.map_or(full_text.len(), |pos| byte_index(full_text, pos));
            let cursor = byte_index(full_text, position).clamp(start, end);
            return Ok(IsolatedQuery {
                full_text: full_text[start..end].to_owned(),
                text_before_cursor: full_text[start..cursor].to_owned(),
                local_tables,
                cursor_in_cte,
            });
        }
    }
    Ok(IsolatedQuery {
        full_text: full_text.to_owned(),
        text_before_cursor: text_before_cursor.to_owned(),
        local_tables,
        cursor_in_cte: false,
    })
}
