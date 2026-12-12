use crate::{
    keys::Modes,
    sql::{Kind, tokens},
};
use pgterm_sql_literals::WORDS;
use reedline::{Completer, CompletionResult, Span, Suggestion};
use std::{
    collections::BTreeMap,
    ops::Range,
    sync::{Arc, RwLock},
};

/// Candidate from a catalog-aware backend. Offsets refer to the original
/// UTF-8 buffer, before case folding, and the supplied order is retained.
pub struct Candidate {
    pub replacement: Range<usize>,
    pub value: String,
    pub display: Option<String>,
    pub description: Option<String>,
}

pub trait CompletionSource: Send {
    fn suggest(&mut self, line: &str, cursor: usize, smart: bool) -> Vec<Candidate>;
}

pub(crate) struct SourceAdapter(pub Box<dyn CompletionSource>, pub Modes);
impl Completer for SourceAdapter {
    fn complete(&mut self, line: &str, pos: usize) -> CompletionResult {
        let suggestions = self
            .0
            .suggest(line, pos, self.1.smart())
            .into_iter()
            .filter(|item| line.get(item.replacement.clone()).is_some())
            .map(|item| Suggestion {
                span: Span::new(item.replacement.start, item.replacement.end),
                value: item.value,
                display_override: item.display,
                description: item.description,
                ..Suggestion::default()
            })
            .collect::<Vec<_>>();
        CompletionResult::fresh(suggestions)
    }
}

#[derive(Clone, Default)]
pub struct Catalog(Arc<RwLock<Vec<String>>>);
impl Catalog {
    /// Update candidate names without discarding what the user is editing.
    pub fn replace_names(&self, names: Vec<String>) {
        *self.0.write().unwrap_or_else(|e| e.into_inner()) = names;
    }
}

pub(crate) struct SqlCompleter {
    pub catalog: Catalog,
    pub modes: Modes,
}
impl SqlCompleter {
    fn candidates(&self, line: &str, cursor: usize) -> Vec<Suggestion> {
        let Some(before) = line.get(..cursor) else {
            return Vec::new();
        };
        let start = before
            .trim_end_matches(|c: char| c.is_alphanumeric() || matches!(c, '_' | '$'))
            .len();
        let typed = &before[start..];
        let prefix = typed.to_lowercase();
        let smart = self.modes.smart();
        let previous = tokens(&before[..start])
            .filter(|t| !matches!(t.kind, Kind::Whitespace | Kind::Comment))
            .last()
            .map(|t| t.text.to_uppercase());
        let options = previous
            .as_ref()
            .and_then(|prev| WORDS.keywords.get(prev))
            .filter(|v| smart && !v.is_empty());
        let lowercase = typed.chars().next_back().is_some_and(char::is_lowercase);
        let mut result = BTreeMap::new();
        let mut add = |name: &str, kind: &str| {
            if !name.to_lowercase().starts_with(&prefix) {
                return;
            }
            let value = if kind == "keyword" && lowercase {
                name.to_lowercase()
            } else {
                name.to_owned()
            };
            result.entry(value.clone()).or_insert_with(|| Suggestion {
                value,
                description: Some(kind.into()),
                span: Span { start, end: cursor },
                ..Default::default()
            });
        };
        let names = self.catalog.0.read().unwrap_or_else(|e| e.into_inner());
        for name in names.iter() {
            add(name, "name");
        }
        if let Some(words) = options {
            for name in words {
                add(name, "keyword");
            }
        } else {
            for name in WORDS.keywords.keys() {
                add(name, "keyword");
            }
            for name in &WORDS.functions {
                add(name, "function");
            }
            for name in &WORDS.datatypes {
                add(name, "datatype");
            }
        }
        result.into_values().collect()
    }
}
impl Completer for SqlCompleter {
    fn complete(&mut self, line: &str, pos: usize) -> CompletionResult {
        CompletionResult::fresh(self.candidates(line, pos))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn catalog_provider_preserves_ranking_and_discards_invalid_byte_ranges() {
        struct Supplied;
        impl CompletionSource for Supplied {
            fn suggest(&mut self, _: &str, pos: usize, smart: bool) -> Vec<Candidate> {
                assert!(smart);
                [("zz", 1), ("bad", 2), ("aa", 1)]
                    .map(|(s, start)| Candidate {
                        value: s.into(),
                        replacement: start..pos,
                        display: None,
                        description: Some("column".into()),
                    })
                    .into()
            }
        }
        let mut engine = SourceAdapter(Box::new(Supplied), Modes::new(true, false, false));
        let actual = engine.complete(" 客", 4);
        let items = actual.suggestions();
        assert_eq!(
            items.iter().map(|x| x.value.as_str()).collect::<Vec<_>>(),
            ["zz", "aa"]
        );
        assert!(items.iter().all(|s| s.span == Span::new(1, 4)));
    }
    #[test]
    fn unicode_span_and_suffix() {
        let c = SqlCompleter {
            modes: Modes::default(),
            catalog: Catalog::default(),
        };
        c.catalog.replace_names(vec!["客户订单".into()]);
        let sql = "SELECT * FROM 客户 WHERE id=1";
        let pos = sql.find(" WHERE").unwrap();
        let found = c
            .candidates(sql, pos)
            .into_iter()
            .find(|v| v.value == "客户订单")
            .unwrap();
        assert_eq!(&sql[found.span.start..found.span.end], "客户");
        assert_eq!(&sql[found.span.end..], " WHERE id=1");
        assert!(c.candidates(sql, pos - 1).is_empty());
    }
}
