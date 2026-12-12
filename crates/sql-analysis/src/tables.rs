//! Table references used by completion and SQL result formatters.
use crate::lexer::{Kind, Token, closing_paren, first_statement, tokenize};
use crate::utils::unquote;
use serde::Serialize;

#[derive(Clone, Debug, Eq, Hash, PartialEq, Serialize)]
pub struct TableReference {
    pub schema: Option<String>,
    pub name: String,
    pub alias: Option<String>,
    pub is_function: bool,
}

impl TableReference {
    pub fn reference(&self) -> String {
        match &self.alias {
            Some(alias) if !alias.is_empty() => alias.clone(),
            _ if self.name.starts_with('"') || is_lower(&self.name) => self.name.clone(),
            _ => format!("\"{}\"", self.name),
        }
    }
}

// Python's str.islower() requires at least one cased character.
fn is_lower(text: &str) -> bool {
    text.chars().any(char::is_lowercase) && !text.chars().any(char::is_uppercase)
}

pub(crate) fn identifier(token: &Token<'_>) -> bool {
    token.kind == Kind::QuotedIdentifier || token.token_type() == "Name"
}

pub(crate) fn significant<'a>(tokens: &[Token<'a>]) -> Vec<Token<'a>> {
    tokens
        .iter()
        .copied()
        .filter(|t| !matches!(t.kind, Kind::Whitespace | Kind::Comment | Kind::Hint))
        .collect()
}

fn alias_at<'a>(tokens: &[Token<'a>], at: usize) -> (Option<&'a str>, usize) {
    let explicit = tokens.get(at).is_some_and(|t| t.is("AS"));
    let index = at + usize::from(explicit);
    let Some(t) = tokens.get(index) else {
        return (None, at);
    };
    if identifier(t) || (explicit && t.kind == Kind::Word && !t.is_dml()) {
        (Some(t.text), index + 1)
    } else {
        (None, at)
    }
}

fn relation(tokens: &[Token<'_>], start: usize, insert: bool) -> (Option<TableReference>, usize) {
    let mut i = start + 1;
    let mut last = &tokens[start];
    let mut schema = None;
    while tokens.get(i).is_some_and(|t| t.is(".")) {
        i += 1;
        let Some(member) = tokens.get(i).filter(|t| {
            identifier(t) || t.is("*") || (t.kind == Kind::Word && t.start == tokens[i - 1].end)
        }) else {
            return (None, i);
        };
        schema = Some(tokens[start].text);
        last = member;
        i += 1;
    }
    let call = tokens
        .get(i)
        .is_some_and(|t| t.is("("))
        .then(|| closing_paren(tokens, i))
        .flatten();
    let separated_call = call.is_some() && tokens[i].start != last.end;
    if let Some(end) = call {
        i = end + 1;
    }
    let (alias_token, next) = alias_at(tokens, i);
    i = next;

    // sqlparse groups comma-separated identifiers into a list. It exposes their
    // original case and aliases directly, bypassing the single-name folding.
    let in_list = (start > 0 && tokens[start - 1].is(","))
        || (tokens.get(i).is_some_and(|t| t.is(","))
            && tokens
                .get(i + 1)
                .is_some_and(|t| identifier(t) || t.token_type() == "Keyword"));
    let mut name = unquote(last.text).to_owned();
    let mut alias = alias_token.map(|s| unquote(s).to_owned());
    let mut schema_name = schema.map(|s| unquote(s).to_owned());
    if alias.is_none() && separated_call && schema.is_none() {
        alias = Some(name.clone());
    }
    if !in_list {
        let schema_quoted = schema.is_some_and(|s| s.starts_with('"'));
        if !schema_quoted {
            schema_name = schema_name.map(|s| s.to_lowercase());
        }
        let quotes: usize = tokens[start..i]
            .iter()
            .map(|t| t.text.matches('"').count())
            .sum();
        let quoted = quotes > 2 || (quotes > 0 && !schema_quoted);
        if alias_token.is_some_and(|s| s.ends_with('"')) {
            alias = alias_token.map(str::to_owned);
        } else if alias.is_none() && quoted && is_lower(&name) {
            alias = Some(format!("\"{name}\""));
        }
        if !quoted && !is_lower(&name) {
            alias.get_or_insert_with(|| name.clone());
            name = name.to_lowercase();
        }
    }
    let is_function = !insert
        && call.is_some()
        && last.kind != Kind::QuotedIdentifier
        && (!in_list || alias_token.is_some() || schema.is_some());
    let item = TableReference {
        schema: schema_name,
        name,
        alias,
        is_function,
    };
    ((!item.name.is_empty()).then_some(item), i)
}

fn table_prefix(t: &Token<'_>) -> bool {
    ["FROM", "INTO", "UPDATE", "COPY", "TABLE"]
        .iter()
        .any(|prefix| t.is(prefix))
        || t.text
            .split_whitespace()
            .next_back()
            .is_some_and(|s| s.eq_ignore_ascii_case("JOIN"))
}

pub fn extract_tables(sql: &str) -> Vec<TableReference> {
    let tokens = significant(first_statement(&tokenize(sql)));
    let insert = tokens.first().is_some_and(|t| t.is("INSERT"));
    let mut references = Vec::new();
    let mut in_from = false;
    let mut i = 0;
    while let Some(token) = tokens.get(i) {
        if token.is("(") {
            if let Some(end) = closing_paren(&tokens, i) {
                let (alias, next) = alias_at(&tokens, end + 1);
                let subquery = tokens[i + 1..end].iter().any(Token::is_dml);
                if in_from
                    && subquery
                    && let Some(alias) = alias
                {
                    references.push(TableReference {
                        schema: None,
                        name: unquote(alias).to_owned(),
                        alias: Some(alias.to_owned()),
                        is_function: false,
                    });
                    i = next;
                    continue;
                }
                if !in_from || !subquery {
                    i = end + 1;
                    continue;
                }
                in_from = false;
            } else if insert && in_from {
                // INSERT INTO t (a, ...  is still being typed.
                break;
            }
        } else if token.is_keyword() && table_prefix(token) {
            in_from = true;
        } else if token.is_keyword() && !token.is_dml() {
            // A bare keyword inside an IdentifierList is ignored, but does
            // not terminate the list of relations that follows it.
            in_from &= tokens.get(i + 1).is_some_and(|t| t.is(","));
        } else if in_from && identifier(token) {
            let (reference, next) = relation(&tokens, i, insert);
            references.extend(reference);
            i = next;
            continue;
        }
        i += 1;
    }
    references
}
