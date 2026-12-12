//! Compile warning presets once per session and inspect borrowed SQL text.
use sqlparser::{
    dialect::PostgreSqlDialect,
    keywords::Keyword,
    tokenizer::{Token, TokenWithSpan, Tokenizer},
};

const BASE: &str = "drop,shutdown,delete,truncate,alter,unconditional_update";

// Keep the existing behavior for the first closing delimiter in a block comment.
sqlparser::derive_dialect!(WarningDialect, PostgreSqlDialect, preserve_type_id = true,
    overrides = { supports_nested_comments = false, supports_string_literal_backslash_escape = true });

#[derive(Default)]
struct Statement {
    prefix: String,
    unguarded: bool,
}

#[derive(Default)]
pub struct WarningPolicy {
    prefixes: Vec<String>,
    check_update: bool,
}

impl WarningPolicy {
    /// An explicit comma-separated CLI value is a literal list, even if
    /// its first element happens to spell a preset.
    pub fn from_cli(value: &str) -> Self {
        if value.contains(',') {
            Self::custom(value.split(','))
        } else {
            Self::from_config(&[value])
        }
    }

    pub fn from_config(values: &[impl AsRef<str>]) -> Self {
        match values.first().map(AsRef::as_ref) {
            Some("true" | "all") => Self::custom(BASE.split(',').chain(["update"])),
            Some("moderate") => Self::custom(BASE.split(',')),
            None | Some("false" | "off" | "") => Self::default(),
            _ => Self::custom(values.iter().map(AsRef::as_ref)),
        }
    }

    fn custom<'a>(values: impl Iterator<Item = &'a str>) -> Self {
        let mut policy = Self::default();
        for value in values {
            policy.check_update |= value == "unconditional_update";
            policy.prefixes.push(value.to_lowercase());
        }
        policy
    }

    fn matches(&self, statement: &Statement) -> bool {
        (self.check_update && statement.unguarded) || self.prefixes.contains(&statement.prefix)
    }

    pub fn is_destructive(&self, sql: &str) -> bool {
        if self.prefixes.is_empty() {
            return false;
        }
        let tokens = tokenize(sql);
        let mut statement = Statement::default();
        let (mut stack, mut leading, mut prefix_done) = (Vec::new(), true, false);
        for span in tokens {
            let token = span.token;
            if let Token::Whitespace(ws) = &token {
                if statement.prefix.is_empty() {
                    let comment = ws.to_string();
                    if comment.starts_with("/*+") || comment.starts_with("--+") {
                        statement.prefix = comment.to_lowercase();
                    }
                }
                prefix_done = !statement.prefix.is_empty();
                continue;
            }
            if leading {
                statement.unguarded =
                    matches!(&token, Token::Word(w) if w.keyword == Keyword::UPDATE);
                leading = false;
            }
            if !prefix_done {
                statement.prefix.push_str(&token.to_string().to_lowercase());
            }
            match token {
                // Only a closed pair groups an inner WHERE in the original.
                Token::LParen => {
                    statement.unguarded &= statement.prefix != "update(";
                    stack.push(statement.unguarded);
                }
                Token::RParen => statement.unguarded = stack.pop().unwrap_or(statement.unguarded),
                Token::Word(w) if w.keyword == Keyword::WHERE => statement.unguarded = false,
                Token::SemiColon if stack.is_empty() => {
                    if self.matches(&statement) {
                        return true;
                    }
                    statement = Statement::default();
                    leading = true;
                    prefix_done = false;
                }
                _ => {}
            }
        }

        !leading && self.matches(&statement)
    }
}

fn tokenize(mut sql: &str) -> Vec<TokenWithSpan> {
    let mut tokens = Vec::new();
    let dialect = WarningDialect::new();
    // sqlparse treats an unmatched opener as punctuation and continues.
    // Token spans count Unicode characters, not UTF-8 bytes.
    loop {
        let start = tokens.len();
        let mut lexer = Tokenizer::new(&dialect, sql).with_unescape(false);
        if lexer.tokenize_with_location_into_buf(&mut tokens).is_ok() {
            break;
        }
        let mut rest = sql.chars();
        let mut column = 0;
        if let Some(last) = tokens[start..].last() {
            let end = last.span.end;
            for _ in 1..end.line {
                rest.by_ref().find(|&c| c == '\n');
            }
            column = end.column.saturating_sub(1) as usize;
        }
        let Some(c) = rest.nth(column) else { break };
        tokens.push(TokenWithSpan::wrap(Token::Char(c)));
        sql = rest.as_str();
    }
    tokens
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_outer_predicates_limit_an_update() {
        let moderate = WarningPolicy::from_cli("moderate");
        for (sql, expected) in [
            ("-- where\nUPDATE 表 SET c = (SELECT 1 WHERE true)", true),
            ("UPDATE t SET a = $$where;$$ WHERE id = 1", false),
            ("UPDATE t SET note = 'where' /* where */", true),
            ("SELECT 1; UPDATE t SET a = 1", true),
            ("SELECT '; DELETE'; UPDATE t SET n=0 WHERE false", false),
            ("SELECT 1; /* comment */ UPDATE t SET n=2", true),
            ("UPDATE t SET a = (SELECT 1 WHERE true) WHERE id = 2", false),
            ("-- DELETE FROM t", false),
            ("SELECT 'a; DROP TABLE t'", false),
        ] {
            assert_eq!(moderate.is_destructive(sql), expected, "{sql}");
        }
    }

    #[test]
    fn cli_lists_and_config_presets_keep_their_distinct_rules() {
        let update = "UPDATE t SET a = 1 WHERE id = 2";
        assert!(WarningPolicy::from_cli("all").is_destructive(update));
        assert!(!WarningPolicy::from_config(&["moderate"]).is_destructive(update));
        assert!(WarningPolicy::from_config(&["DeLeTe"]).is_destructive("DELETE FROM t"));
        assert!(!WarningPolicy::from_config(&["off", "delete"]).is_destructive("DELETE FROM t"));
        assert!(WarningPolicy::from_cli("off,delete").is_destructive("DELETE FROM t"));
        assert!(!WarningPolicy::from_cli("drop, alter").is_destructive("ALTER TABLE t"));
        assert!(!WarningPolicy::default().is_destructive("DROP TABLE t"));
    }
}
