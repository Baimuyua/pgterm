mod brackets;

use crate::{
    sql::{Kind, tokens},
    style::{apply_style, configured_style, parse_color},
};
use nu_ansi_term::Style;
use pgterm_sql_literals::WORDS;
use reedline::{Highlighter, StyledText};

pub(crate) struct SqlHighlighter {
    styles: [Style; 5],
    bracket_cursor: Style,
    bracket_other: Style,
}

impl SqlHighlighter {
    pub(crate) fn new(theme: &str, overrides: &[(String, String)]) -> Self {
        let themes: serde_json::Value =
            serde_json::from_str(include_str!("../data/syntax-themes.json")).unwrap_or_default();
        let slots = themes.get(theme).or_else(|| themes.get("native"));
        let mut styles = [Style::default(); 5];
        for (idx, style) in styles.iter_mut().enumerate() {
            if let Some(x) = slots.and_then(|items| items.get(idx)) {
                style.foreground = x[0].as_str().and_then(parse_color);
                style.background = x[1].as_str().and_then(parse_color);
                style.is_bold = x[2].as_bool().unwrap_or(false);
                style.is_italic = x[3].as_bool().unwrap_or(false);
                style.is_underline = x[4].as_bool().unwrap_or(false);
            }
        }
        for (name, spec) in overrides {
            let index = match name.as_str() {
                "keyword" | "Token.Keyword" => 0,
                "comment" | "Token.Comment" => 1,
                "literal.string" | "Token.Literal.String" => 2,
                "literal.number" | "Token.Literal.Number" => 3,
                "error" | "Token.Error" => 4,
                _ => continue,
            };
            apply_style(&mut styles[index], spec);
        }
        Self {
            styles,
            bracket_cursor: configured_style(
                overrides,
                "matching-bracket.cursor",
                "#ff8888 bg:#880000",
            ),
            bracket_other: configured_style(
                overrides,
                "matching-bracket.other",
                "#000000 bg:#aacccc",
            ),
        }
    }

    fn syntax(&self, line: &str) -> StyledText {
        let mut output = StyledText::new();
        for token in tokens(line) {
            let text = token.text;
            let style = match token.kind {
                Kind::Word
                    if token.is_keyword() || WORDS.keywords.contains_key(&text.to_uppercase()) =>
                {
                    self.styles[0]
                }
                Kind::Comment | Kind::Hint => self.styles[1],
                Kind::QuotedIdentifier | Kind::String => self.styles[2],
                Kind::Number => self.styles[3],
                Kind::Error => self.styles[4],
                _ => Style::default(),
            };
            output.push((style, text.to_owned()));
        }
        output
    }
}

impl Highlighter for SqlHighlighter {
    fn highlight(&self, line: &str, cursor: usize) -> StyledText {
        let mut output = self.syntax(line);
        if let Some((active, partner)) = brackets::matching_pair(line, cursor) {
            output.style_range(active, active + 1, self.bracket_cursor);
            output.style_range(partner, partner + 1, self.bracket_other);
        }
        output
    }

    fn highlight_submitted(&self, line: &str, _: usize) -> StyledText {
        self.syntax(line)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bracket_colors_apply_to_both_ends_only_while_editing() {
        let h = SqlHighlighter::new(
            "default",
            &[("matching-bracket.cursor".into(), "bold".into())],
        );
        let sql = "SELECT (表[1])";
        let styled = h.highlight(sql, sql.len());
        assert!(styled.buffer.contains(&(h.bracket_cursor, ")".into())));
        assert!(h.bracket_cursor.is_bold);
        assert!(styled.buffer.contains(&(h.bracket_other, "(".into())));
        assert_eq!(
            h.highlight_submitted(sql, sql.len()).buffer,
            h.syntax(sql).buffer
        );
    }

    #[test]
    fn styling_does_not_change_the_buffer() {
        let highlighter = SqlHighlighter::new("default", &[]);
        for text in [
            "SELECT '你🙂' -- remark",
            "select $$\ntext;$$, 123",
            "a\tb;\n",
            "SELECT \"",
        ] {
            let styled = highlighter.highlight(text, text.len());
            assert_eq!(
                styled
                    .buffer
                    .iter()
                    .map(|(_, s)| s.as_str())
                    .collect::<String>(),
                text
            );
        }
    }
}
