//! Decode the PostgreSQL text array grammar, retaining quoted NULLs,
//! nested dimensions, escaped delimiters and the original numeric lexemes.
use std::{borrow::Cow, fmt::Write};

#[derive(Clone, Copy)]
pub(super) enum Style<'a> {
    List,
    Literal(&'a str),
    Json,
}

pub(super) fn supported(oid: u32) -> bool {
    matches!(
        oid,
        1000 | 1002
            | 1003
            | 1005
            | 1007
            | 1009
            | 1014
            | 1015
            | 1016
            | 1021
            | 1022
            | 1028
            | 1231
            | 2951
    )
}

pub(super) fn render(text: &str, oid: u32, style: Style<'_>) -> Option<String> {
    let mut tail = if text.starts_with('[') {
        text.split_once('=')?.1
    } else {
        text
    };
    if !tail.starts_with('{') || !tail.ends_with('}') {
        return None;
    }
    let mut out = String::with_capacity(tail.len() + 4);
    let mut depth = 0usize;
    while !tail.is_empty() {
        match tail.as_bytes()[0] {
            b'{' => {
                depth += 1;
                out.push(if matches!(style, Style::Literal(_)) {
                    '{'
                } else {
                    '['
                });
            }
            b'}' => {
                depth = depth.checked_sub(1)?;
                out.push(if matches!(style, Style::Literal(_)) {
                    '}'
                } else {
                    ']'
                });
            }
            b',' => out.push_str(if matches!(style, Style::List) {
                ", "
            } else {
                ","
            }),
            _ => {
                let (value, quoted, rest) = element(tail)?;
                tail = rest;
                if !quoted && value == "NULL" {
                    out.push_str(match style {
                        Style::Json => "null",
                        Style::Literal(null) => null,
                        Style::List => "None",
                    });
                } else if oid == 1000 {
                    out.push_str(match (style, value.as_ref()) {
                        (Style::Json, "t") => "true",
                        (Style::Json, "f") => "false",
                        (_, "t") => "True",
                        (_, "f") => "False",
                        _ => return None,
                    });
                } else if matches!(oid, 1005 | 1007 | 1016 | 1021 | 1022 | 1028 | 1231) {
                    if matches!(style, Style::List) && oid == 1231 {
                        let _ = write!(out, "Decimal('{value}')");
                    } else if matches!(style, Style::Json)
                        && value.parse::<serde_json::Number>().is_err()
                    {
                        out.push_str(&serde_json::to_string(&*value).ok()?);
                    } else {
                        out.push_str(&value);
                        if matches!(oid, 1021 | 1022) && value.parse::<i64>().is_ok() {
                            out.push_str(".0");
                        }
                    }
                } else {
                    match style {
                        Style::Literal(_) => out.push_str(&value),
                        Style::Json => out.push_str(&serde_json::to_string(&*value).ok()?),
                        Style::List => quoted_value(&mut out, &value),
                    }
                }
                continue;
            }
        }
        tail = &tail[1..];
    }
    (depth == 0).then_some(out)
}

fn element(s: &str) -> Option<(Cow<'_, str>, bool, &str)> {
    let quoted = s.starts_with('"');
    let s = &s[usize::from(quoted)..];
    let mut start = 0;
    let mut chars = s.char_indices();
    let mut buf = String::new();
    while let Some((i, ch)) = chars.next() {
        if ch == '\\' {
            buf.push_str(&s[start..i]);
            let (n, next) = chars.next()?;
            buf.push(next);
            start = n + next.len_utf8();
        } else if quoted && ch == '"' || !quoted && matches!(ch, ',' | '}') {
            let value = if start == 0 {
                Cow::Borrowed(&s[..i])
            } else {
                buf.push_str(&s[start..i]);
                Cow::Owned(buf)
            };
            return Some((value, quoted, &s[i + usize::from(quoted)..]));
        }
    }
    None
}

fn quoted_value(out: &mut String, value: &str) {
    let quote = if value.contains('\'') && !value.contains('"') {
        '"'
    } else {
        '\''
    };
    out.push(quote);
    for c in value.chars() {
        match c {
            '\r' => out.push_str("\\r"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            c if c == quote || c == '\\' => {
                out.push('\\');
                out.push(c);
            }
            c => out.push(c),
        }
    }
    out.push(quote);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn quoted_null_and_escaped_unicode_elements_survive() {
        let s = r#"[2:6]={"NULL",NULL,"a,b","a\"中","\\"}"#;
        assert_eq!(
            render(s, 1009, Style::Json).unwrap(),
            r#"["NULL",null,"a,b","a\"中","\\"]"#
        );
        assert_eq!(
            render("{{1,2},{3,NULL}}", 1007, Style::List).unwrap(),
            "[[1, 2], [3, None]]"
        );
        assert_eq!(
            render("{t,f,NULL}", 1000, Style::Literal("-")).unwrap(),
            "{True,False,-}"
        );
    }
}
