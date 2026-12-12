//! Shared PostgreSQL vocabulary. The original JSON is the only runtime data source
//! and is embedded in the executable at compile time.
#![forbid(unsafe_code)]

use indexmap::IndexMap;
use serde::Deserialize;
use std::{collections::BTreeSet, sync::LazyLock};

/// Shared by the editor, highlighter and database-aware completer.
pub static WORDS: LazyLock<Lexicon> =
    LazyLock::new(|| Lexicon::load().expect("valid embedded SQL literals"));

/// Top-level keywords and their continuations retain the order in the source file.
/// The three lists correspond to the original tuple-returning lookups.
#[derive(Debug, Deserialize)]
pub struct Lexicon {
    pub keywords: IndexMap<String, Vec<String>>,
    pub functions: Vec<String>,
    pub datatypes: Vec<String>,
    pub reserved: Vec<String>,
}

impl Lexicon {
    /// Deserialize directly into the ordered map. Passing through a sorted JSON
    /// object first would change the order used by the prioritizer.
    pub fn load() -> serde_json::Result<Self> {
        serde_json::from_str(include_str!("../data/pgliterals.json"))
    }

    /// Membership for identifier quoting. Build once per completer.
    pub fn reserved_words(&self) -> BTreeSet<&str> {
        self.reserved.iter().map(String::as_str).collect()
    }

    /// Unlike the prioritizer's top-level keywords, this includes continuations.
    pub fn all_keywords(&self) -> BTreeSet<&str> {
        self.keywords
            .keys()
            .chain(self.keywords.values().flatten())
            .map(String::as_str)
            .collect()
    }

    /// Initial naive completion pool, before adding names from the catalog.
    pub fn all_completions(&self) -> BTreeSet<&str> {
        let mut values = self.all_keywords();
        values.extend(self.functions.iter().map(String::as_str));
        values
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    #[test]
    fn matches_original_callers() -> serde_json::Result<()> {
        let original: Value = serde_json::from_str(include_str!("../tests/callers.json"))?;
        let words = Lexicon::load()?;
        assert_eq!(
            json!(words.keywords.keys().collect::<Vec<_>>()),
            original["keyword_roots"]
        );
        assert_eq!(
            json!(words.keywords.iter().collect::<Vec<_>>()),
            original["keyword_tree"]
        );
        assert_eq!(json!(words.functions), original["functions"]);
        assert_eq!(json!(words.datatypes), original["datatypes"]);
        assert_eq!(json!(words.reserved), original["reserved"]);
        assert_eq!(json!(words.reserved_words()), original["reserved_words"]);
        assert_eq!(json!(words.all_keywords()), original["all_keywords"]);
        assert_eq!(json!(words.all_completions()), original["all_completions"]);
        Ok(())
    }
}
