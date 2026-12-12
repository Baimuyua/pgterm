use std::collections::HashMap;
use std::sync::LazyLock;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Word,
    QuotedIdentifier,
    String,
    Number,
    Whitespace,
    Comment,
    Hint,
    Symbol,
    Error,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Token<'a> {
    pub text: &'a str,
    pub start: usize,
    pub end: usize,
    pub kind: Kind,
    token_type: &'static str,
}

impl Token<'_> {
    pub fn is(&self, text: &str) -> bool {
        self.text.eq_ignore_ascii_case(text)
    }

    pub fn is_keyword(&self) -> bool {
        self.token_type.starts_with("Keyword")
    }

    pub fn is_dml(&self) -> bool {
        self.token_type == "Keyword.DML"
    }

    pub fn token_type(&self) -> &'static str {
        self.token_type
    }

    pub fn is_unclosed_quote(&self) -> bool {
        self.kind == Kind::Error && matches!(self.text, "'" | "$")
    }
}

static WORD_TYPES: LazyLock<HashMap<&str, &str>> = LazyLock::new(|| {
    include_str!("../data/word-types.tsv")
        .lines()
        .filter_map(|line| line.split_once('\t'))
        .collect()
});

pub(crate) fn is_space(c: char) -> bool {
    c.is_whitespace() || matches!(c, '\u{1c}'..='\u{1f}')
}

pub(crate) fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

fn tag_initial(c: char) -> bool {
    c == '_'
        || c.is_ascii_alphabetic()
        || matches!(c, 'À'..='Ü' | 'à'..='ö' | 'ø'..='ü' | 'İ' | 'ı' | 'ſ' | 'K')
}

fn prefix(text: &str, keep: impl Fn(char) -> bool) -> usize {
    text.find(|c| !keep(c)).unwrap_or(text.len())
}

fn quoted_end(text: &str, quote: char) -> Option<usize> {
    let mut chars = text.char_indices().skip(1).peekable();
    let mut fallback = None;
    while let Some((offset, c)) = chars.next() {
        if c == '\\' && chars.peek().is_some_and(|&(_, next)| next == quote) {
            fallback = chars.next().map(|(index, ch)| index + ch.len_utf8());
        } else if c == quote {
            let end = offset + c.len_utf8();
            if chars.peek().is_none_or(|&(_, next)| next != quote) {
                return Some(end);
            }
            fallback = Some(end);
            chars.next();
        }
    }
    fallback
}

fn line_end(text: &str) -> usize {
    text.find(['\r', '\n']).map_or(text.len(), |offset| {
        offset
            + if text[offset..].starts_with("\r\n") {
                2
            } else {
                1
            }
    })
}

fn read_word(
    text: &str,
    word_end: usize,
    preceding: Option<char>,
    word: &mut String,
) -> (Kind, &'static str, usize) {
    // Reuse the scanner's scratch space. Returned tokens borrow only the input.
    let raw = &text[..word_end];
    word.clear();
    if raw.is_ascii() {
        word.push_str(raw);
        word.make_ascii_uppercase();
    } else {
        word.extend(raw.chars().flat_map(char::to_uppercase));
    }
    if matches!(
        word.as_str(),
        "CASE" | "IN" | "VALUES" | "USING" | "FROM" | "AS"
    ) {
        return (Kind::Word, "Keyword", word_end);
    }
    if preceding == Some('.') && text.chars().next().is_some_and(tag_initial) {
        return (Kind::Word, "Name", prefix(text, is_word));
    }
    let candidates: &[&str] = match word.as_str() {
        "LEFT" | "RIGHT" | "FULL" => &["OUTER JOIN", "INNER JOIN", "STRAIGHT JOIN", "JOIN"],
        "INNER" | "OUTER" | "STRAIGHT" | "CROSS" | "NATURAL" => &["JOIN"],
        "END" => &["IF", "LOOP", "WHILE", "FOR", "CASE"],
        "IF" => &["NOT EXISTS", "EXISTS"],
        "NOT" => &["NULL", "LIKE", "ILIKE", "RLIKE", "REGEXP BINARY", "REGEXP"],
        "ASC" | "DESC" => &["NULLS FIRST", "NULLS LAST"],
        "NULLS" => &["FIRST", "LAST"],
        "UNION" => &["ALL"],
        "CREATE" => &["OR REPLACE"],
        "GROUP" | "ORDER" => &["BY"],
        "PRIMARY" => &["KEY"],
        "HANDLER" => &["FOR"],
        "DOUBLE" => &["PRECISION"],
        "LATERAL" => &[
            "VIEW EXPLODE",
            "VIEW INLINE",
            "VIEW PARSE_URL_TUPLE",
            "VIEW POSEXPLODE",
            "VIEW STACK",
        ],
        "REGEXP" => &["BINARY"],
        _ => &[],
    };
    let suffix = &text[word_end..];
    for candidate in candidates {
        let mut rest = suffix;
        let mut matched = true;
        for expected in candidate.split(' ') {
            let after_space = rest.trim_start_matches(is_space);
            let end = prefix(after_space, is_word);
            if after_space.len() == rest.len() || !after_space[..end].eq_ignore_ascii_case(expected)
            {
                matched = false;
                break;
            }
            rest = &after_space[end..];
        }
        if matched {
            let ty = match word.as_str() {
                "CREATE" => "Keyword.DDL",
                "ASC" | "DESC" | "NULLS" => "Keyword.Order",
                "DOUBLE" => "Name.Builtin",
                "REGEXP" => "Operator.Comparison",
                "NOT" if *candidate != "NULL" => "Operator.Comparison",
                _ => "Keyword",
            };
            return (Kind::Word, ty, text.len() - rest.len());
        }
    }
    let next = suffix.trim_start_matches(is_space);
    let member = next
        .strip_prefix('.')
        .is_some_and(|after| after.chars().next().is_none_or(|c| !c.is_numeric()));
    let ty = if suffix.starts_with('(') || member {
        "Name"
    } else if matches!(word.as_str(), "ASC" | "DESC") {
        "Keyword.Order"
    } else if matches!(word.as_str(), "LIKE" | "ILIKE" | "RLIKE" | "REGEXP") {
        "Operator.Comparison"
    } else {
        WORD_TYPES.get(word.as_str()).copied().unwrap_or("Name")
    };
    (Kind::Word, ty, word_end)
}

fn number(text: &str) -> Option<usize> {
    let unsigned = text.strip_prefix('-').unwrap_or(text);
    let integer = prefix(unsigned, |c| c.is_ascii_digit());
    let rest = &unsigned[integer..];
    let mut end = integer;
    if let Some(fraction) = rest.strip_prefix('.') {
        let digits = prefix(fraction, |c| c.is_ascii_digit());
        if integer > 0 || digits > 0 {
            end += 1 + digits;
        }
    }
    if end == 0 {
        return None;
    }
    if let Some(exponent) = unsigned[end..].strip_prefix(['e', 'E']) {
        let digits = exponent.strip_prefix('-').unwrap_or(exponent);
        let count = prefix(digits, |c| c.is_ascii_digit());
        if count > 0 {
            end += 1 + exponent.len() - digits.len() + count;
        }
    }
    if unsigned[end..].chars().next().is_some_and(tag_initial) {
        return None;
    }
    Some(text.len() - unsigned.len() + end)
}

fn read_token(
    text: &str,
    first: char,
    preceding: Option<char>,
    word: &mut String,
) -> (Kind, &'static str, usize) {
    use Kind::*;
    if matches!(first, '\n' | '\r') {
        return (Whitespace, "Text.Whitespace.Newline", line_end(text));
    }
    if is_space(first) {
        return (Whitespace, "Text.Whitespace", first.len_utf8());
    }
    if text.starts_with("--") || text.starts_with("# ") {
        return if text.as_bytes().get(2) == Some(&b'+') {
            (Hint, "Comment.Single.Hint", line_end(text))
        } else {
            (Comment, "Comment.Single", line_end(text))
        };
    }
    if let Some(end) = text.strip_prefix("/*").and_then(|body| body.find("*/")) {
        return if text.starts_with("/*+") {
            (Hint, "Comment.Multiline.Hint", end + 4)
        } else {
            (Comment, "Comment.Multiline", end + 4)
        };
    }
    if matches!(first, '\'' | '"' | '\x60' | '´') {
        return match quoted_end(text, first) {
            Some(end) if first == '\'' => (String, "Literal.String.Single", end),
            Some(end) if first == '"' => (QuotedIdentifier, "Literal.String.Symbol", end),
            Some(end) => (QuotedIdentifier, "Name", end),
            None => (Error, "Error", first.len_utf8()),
        };
    }
    if first == '['
        && !preceding.is_some_and(|c| is_word(c) || matches!(c, ']' | ')'))
        && let Some(end) = text[1..].find(['[', ']'])
        && end > 0
        && text.as_bytes()[end + 1] == b']'
    {
        return (QuotedIdentifier, "Name", end + 2);
    }
    if first == '$' {
        let body = &text[1..];
        let length = prefix(body, is_word);
        if body.as_bytes().get(length) == Some(&b'$')
            && body
                .chars()
                .next()
                .is_some_and(|c| c == '$' || tag_initial(c))
            && !preceding.is_some_and(|c| is_word(c) || matches!(c, '"' | '$'))
        {
            let tag = &text[..length + 2];
            if let Some(end) = text[tag.len()..].find(tag) {
                return (String, "Literal", 2 * tag.len() + end);
            }
        }
    }
    if matches!(first, ':' | '$' | '?') && !preceding.is_some_and(is_word) {
        let end = 1 + prefix(&text[1..], is_word);
        if end > 1 || first == '?' {
            return (Symbol, "Name.Placeholder", end);
        }
    }
    if first == '\\'
        && let end @ 1.. = prefix(&text[1..], is_word)
    {
        return (Symbol, "Command", end + 1);
    }
    if (first.is_ascii_digit() || matches!(first, '-' | '.'))
        && let Some(end) = number(text)
    {
        return (Number, "Literal.Number", end);
    }
    if is_word(first) {
        return read_word(
            text,
            prefix(text, |c| is_word(c) || matches!(c, '$' | '#')),
            preceding,
            word,
        );
    }
    for (symbol, ty) in [
        ("::", "Punctuation"),
        (":=", "Assignment"),
        ("->>", "Operator"),
        ("->", "Operator"),
        ("#>>", "Operator"),
        ("#>", "Operator"),
        ("@>", "Operator"),
        ("<@", "Operator"),
        ("#-", "Operator"),
    ] {
        if text.starts_with(symbol) {
            return (Symbol, ty, symbol.len());
        }
    }
    if ";:()[],.".contains(first) {
        (Symbol, "Punctuation", 1)
    } else if first == '*' {
        (Symbol, "Wildcard", 1)
    } else if "<>=~!".contains(first) {
        (
            Symbol,
            "Operator.Comparison",
            prefix(text, |c| "<>=~!".contains(c)),
        )
    } else if "+/@#%^&|-".contains(first) {
        (
            Symbol,
            "Operator",
            prefix(text, |c| "+/@#%^&|-".contains(c)),
        )
    } else {
        (Error, "Error", first.len_utf8())
    }
}

/// Stream SQL tokens with byte offsets into the original UTF-8 text.
/// Consumers that need indexed lookahead can use `tokenize`.
pub fn tokens(sql: &str) -> impl Iterator<Item = Token<'_>> {
    let mut offset = 0;
    let mut preceding = None;
    let mut word = String::new();
    std::iter::from_fn(move || {
        let start = offset;
        let remaining = &sql[start..];
        let first = remaining.chars().next()?;
        let (kind, token_type, size) = read_token(remaining, first, preceding, &mut word);
        let text = &remaining[..size];
        offset += size;
        preceding = text.chars().next_back();
        Some(Token {
            text,
            start,
            end: offset,
            kind,
            token_type,
        })
    })
}

pub fn tokenize(sql: &str) -> Vec<Token<'_>> {
    tokens(sql).collect()
}

pub fn closing_paren(tokens: &[Token<'_>], index: usize) -> Option<usize> {
    if tokens.get(index)?.text != "(" {
        return None;
    }
    let mut depth = 0;
    for (offset, tok) in tokens.get(index..)?.iter().enumerate() {
        match tok.text {
            "(" => depth += 1,
            ")" if depth == 1 => return Some(index + offset),
            ")" => depth -= 1,
            _ => (),
        }
    }
    None
}

pub fn first_statement<'t, 's>(tokens: &'t [Token<'s>]) -> &'t [Token<'s>] {
    let mut depth = 0i32;
    for (index, token) in tokens.iter().enumerate() {
        match token.text {
            "(" => depth += 1,
            ")" => depth = (depth - 1).max(0),
            ";" if depth == 0 => {
                let trailing = tokens[index + 1..]
                    .iter()
                    .take_while(|t| t.kind == Kind::Whitespace || t.token_type == "Comment.Single");
                return &tokens[..index + 1 + trailing.count()];
            }
            _ => (),
        }
    }
    tokens
}
