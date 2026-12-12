use crate::{
    sql::{Kind, tokens},
    style::{apply_style, parse_color},
};
use nu_ansi_term::Style;
use pgcli_sql_literals::WORDS;
use reedline::{Highlighter, StyledText};

pub(crate) struct SqlHighlighter {
    styles: [Style; 5],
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
        Self { styles }
    }
}

impl Highlighter for SqlHighlighter {
    fn highlight(&self, line: &str, _: usize) -> StyledText {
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

#[cfg(test)]
mod tests {
    use super::*;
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
