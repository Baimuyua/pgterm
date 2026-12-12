use crate::lexer::{Kind, Token, first_statement, is_space, is_word, tokenize};
use serde::Serialize;

#[derive(Debug, Clone, Copy)]
pub enum WordCharacters {
    Alphanumeric,
    ManyPunctuations,
    MostPunctuations,
    AllPunctuations,
}

impl WordCharacters {
    pub fn from_config(value: &str) -> Option<Self> {
        Some(match value {
            "alphanum_underscore" => Self::Alphanumeric,
            "many_punctuations" => Self::ManyPunctuations,
            "most_punctuations" => Self::MostPunctuations,
            "all_punctuations" => Self::AllPunctuations,
            _ => return None,
        })
    }
}

pub fn last_word(text: &str, include: WordCharacters) -> &str {
    let matches = |c| {
        !is_space(c)
            && match include {
                WordCharacters::Alphanumeric => is_word(c),
                WordCharacters::ManyPunctuations => !"():,".contains(c),
                WordCharacters::MostPunctuations => !".():,".contains(c),
                WordCharacters::AllPunctuations => true,
            }
    };
    let start = text
        .char_indices()
        .rev()
        .find(|&(_, c)| !matches(c))
        .map_or(0, |(offset, c)| offset + c.len_utf8());
    &text[start..]
}

pub fn is_open_quote(sql: &str) -> bool {
    crate::lexer::tokens(sql).any(|t| t.is_unclosed_quote())
}

pub fn find_prev_keyword(sql: &str, n_skip: i64) -> (Option<Token<'_>>, &str) {
    let tokens = tokenize(sql);
    let tokens = first_statement(&tokens);
    let count = tokens.len() as i128;
    let stop = count - i128::from(n_skip);
    let stop = if stop < 0 { count + stop } else { stop };
    let visible = &tokens[..stop.clamp(0, count) as usize];
    let token = visible.iter().rev().copied().find(|token| {
        token.text == "("
            || token.is_keyword()
                && !["AND", "OR", "NOT", "BETWEEN"]
                    .iter()
                    .any(|op| token.is(op))
    });
    (token, token.map_or("", |token| &sql[..token.end]))
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PartialIdentifier {
    pub value: String,
    pub name: Option<String>,
    pub schema: Option<String>,
    pub alias: Option<String>,
}

pub(crate) fn unquote(text: &str) -> &str {
    if text.len() > 1 {
        for quote in ['"', '\'', '\x60'] {
            if let Some(body) = text
                .strip_prefix(quote)
                .and_then(|value| value.strip_suffix(quote))
            {
                return body;
            }
        }
    }
    text
}

fn is_name(token: &Token<'_>) -> bool {
    matches!(token.kind, Kind::Word | Kind::QuotedIdentifier)
        && token.token_type() != "Name.Builtin"
        && !token.is_keyword()
        && !token.token_type().starts_with("Operator")
}

pub fn parse_partial_identifier(word: &str) -> Result<Option<PartialIdentifier>, String> {
    let tokens = tokenize(word);
    if tokens.iter().all(|t| t.kind == Kind::Whitespace) {
        return Err("IndexError: list index out of range".into());
    }
    if tokens
        .iter()
        .any(|t| t.kind == Kind::Error && t.text == "\"")
    {
        return parse_partial_identifier(&format!("{word}\""));
    }
    let tokens = first_statement(&tokens);
    if tokens.first().is_none_or(|token| !is_name(token))
        || tokens
            .last()
            .is_some_and(|token| token.kind == Kind::Whitespace)
    {
        return Ok(None);
    }

    let mut schema = None;
    let mut name = Some(unquote(tokens[0].text));
    let mut alias = None;
    let mut i = 1;
    while i < tokens.len() {
        let token = tokens[i];
        if token.text == "." {
            schema.get_or_insert(unquote(tokens[0].text));
            name = None;
            i += 1;
            while tokens
                .get(i)
                .is_some_and(|token| token.kind == Kind::Whitespace)
            {
                i += 1;
                alias = tokens
                    .get(i)
                    .filter(|token| is_name(token))
                    .map(|token| unquote(token.text));
            }
            if let Some(next) = tokens.get(i) {
                if !is_name(next) && next.text != "*" {
                    return Ok(None);
                }
                name = Some(unquote(next.text));
                i += 1;
            }
        } else if token.text == "::"
            && tokens
                .get(i + 1)
                .is_some_and(|next| next.kind == Kind::Word)
        {
            i += 2;
        } else {
            let mut tail = tokens[i..].iter().filter(|t| t.kind != Kind::Whitespace);
            let Some(mut next) = tail.next() else {
                return Ok(None);
            };
            let explicit = next.is("AS");
            if explicit {
                let Some(after_as) = tail.next() else {
                    return Ok(None);
                };
                next = after_as;
                if next.is_dml() || next.token_type() == "Keyword.DDL" {
                    return Ok(None);
                }
                if is_name(next) || next.is_keyword() || next.kind == Kind::String {
                    alias = Some(unquote(next.text));
                }
                while let Some(dot) = tail.next() {
                    if dot.text != "." {
                        return Ok(None);
                    }
                    let Some(member) = tail.next().filter(|member| is_name(member)) else {
                        return Ok(None);
                    };
                    alias = Some(unquote(member.text));
                }
                break;
            }
            if tail.next().is_some() || !(is_name(next) || next.kind == Kind::String) {
                return Ok(None);
            }
            if token.kind == Kind::Whitespace {
                alias = Some(unquote(next.text));
            } else if !is_name(next) {
                return Ok(None);
            }
            break;
        }
    }
    Ok(Some(PartialIdentifier {
        value: word.to_owned(),
        name: name.map(str::to_owned),
        schema: schema.map(str::to_owned),
        alias: alias.map(str::to_owned),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keyword_positions_and_quotes() {
        let (keyword, before) = find_prev_keyword("WITH 名 AS (SELECT col FROM 表; ", 2);
        assert_eq!(keyword.map(|t| t.text), Some("FROM"));
        assert_eq!(before, "WITH 名 AS (SELECT col FROM");
        assert!(is_open_quote("select 1; $tag$内容"));
        assert!(!is_open_quote("select $tag$内容$tag$"));
    }
}
