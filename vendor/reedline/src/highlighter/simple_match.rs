use crate::highlighter::Highlighter;
use crate::StyledText;
use nu_ansi_term::{Color, Style};

/// Highlight all matches for a given search string in a line
///
/// Default style:
///
/// - non-matching text: Default style
/// - matching text: Green foreground color
pub struct SimpleMatchHighlighter {
    neutral_style: Style,
    match_style: Style,
    query: String,
}

impl Default for SimpleMatchHighlighter {
    fn default() -> Self {
        Self {
            neutral_style: Style::default(),
            match_style: Style::new().fg(Color::Green),
            query: String::default(),
        }
    }
}

impl Highlighter for SimpleMatchHighlighter {
    fn highlight(&self, line: &str, _cursor: usize) -> StyledText {
        self.highlight_with_search(line, crate::history::exact_substring)
    }
}

impl SimpleMatchHighlighter {
    pub(crate) fn highlight_with_search(
        &self,
        mut line: &str,
        search: crate::history::SubstringSearch,
    ) -> StyledText {
        let mut styled_text = StyledText::new();
        if self.query.is_empty() {
            styled_text.push((self.neutral_style, line.to_owned()));
        } else {
            while let Some(range) = search(line, &self.query) {
                let Some(mat) = line.get(range.clone()).filter(|s| !s.is_empty()) else {
                    break;
                };
                if range.start > 0 {
                    styled_text.push((self.neutral_style, line[..range.start].to_owned()));
                }
                styled_text.push((self.match_style, mat.to_owned()));
                line = &line[range.end..];
            }
            if !line.is_empty() {
                styled_text.push((self.neutral_style, line.to_owned()));
            }
        }
        styled_text
    }

    /// Create a simple highlighter that styles every exact match of `query`.
    pub fn new(query: String) -> Self {
        Self {
            query,
            ..Self::default()
        }
    }

    /// Update query string to match
    #[must_use]
    pub fn with_query(mut self, query: String) -> Self {
        self.query = query;
        self
    }

    /// Set style for the matches found
    #[must_use]
    pub fn with_match_style(mut self, match_style: Style) -> Self {
        self.match_style = match_style;
        self
    }

    /// Set style for the text that does not match the query
    #[must_use]
    pub fn with_neutral_style(mut self, neutral_style: Style) -> Self {
        self.neutral_style = neutral_style;
        self
    }
}
