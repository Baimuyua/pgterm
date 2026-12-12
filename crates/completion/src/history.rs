use crate::WORDS;
use pgterm_sql_analysis::lexer::tokens;
use std::{collections::HashMap, sync::LazyLock};

// SQL keywords may overlap ("REFRESH MATERIALIZED VIEW", "MATERIALIZED VIEW").
// Only examine plausible keywords at each word boundary in the normalized query.
static BY_INITIAL: LazyLock<HashMap<char, Vec<&'static str>>> = LazyLock::new(|| {
    let mut groups = HashMap::<_, Vec<_>>::new();
    for keyword in WORDS.keywords.keys() {
        if let Some(first) = keyword.chars().next() {
            groups.entry(first).or_default().push(keyword.as_str());
        }
    }
    groups
});

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

#[derive(Default)]
pub(super) struct History {
    names: HashMap<String, usize>,
    keywords: HashMap<&'static str, usize>,
}

impl History {
    pub fn count(&self, name: &str, strict: bool) -> usize {
        let count = if strict {
            self.keywords.get(name)
        } else {
            self.names.get(name)
        };
        count.copied().unwrap_or_default()
    }

    pub fn clear_names(&mut self) {
        self.names.clear();
    }

    pub fn record(&mut self, query: &str, include_names: bool) {
        if include_names {
            for t in tokens(query).filter(|t| t.token_type().starts_with("Name")) {
                if let Some(n) = self.names.get_mut(t.text) {
                    *n += 1;
                } else {
                    self.names.insert(t.text.to_owned(), 1);
                }
            }
        }
        let mut text = String::with_capacity(query.len());
        for word in query.split_whitespace() {
            if !text.is_empty() {
                text.push(' ');
            }
            text.extend(word.chars().flat_map(char::to_uppercase));
        }
        let mut in_word = false;
        for (i, c) in text.char_indices() {
            let boundary = !in_word;
            in_word = is_word(c);
            if boundary && let Some(keywords) = BY_INITIAL.get(&c) {
                for &keyword in keywords {
                    if let Some(rest) = text[i..].strip_prefix(keyword)
                        && !rest.chars().next().is_some_and(is_word)
                    {
                        *self.keywords.entry(keyword).or_default() += 1;
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_overlapping_and_multiword_keywords_at_unicode_boundaries() {
        let mut history = History::default();
        let query = "Refresh\tmaterialized\n  view test; select,SELECT;表select select_foo select2";
        history.record(query, false);
        assert_eq!(history.count("REFRESH MATERIALIZED VIEW", true), 1);
        assert_eq!(history.count("MATERIALIZED VIEW", true), 1);
        assert_eq!(history.count("SELECT", true), 2);
        assert_eq!(history.count("test", false), 0);
    }
}
