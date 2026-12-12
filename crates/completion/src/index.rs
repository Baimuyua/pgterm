//! Derived names live exactly as long as the catalog snapshot. Search-path
//! visibility and ranking still use the current session on every request.
use crate::{Catalog, Settings, WORDS, names::escape};
use pgterm_terminal::Candidate;
use std::{ops::Range, sync::OnceLock};

#[derive(Default)]
pub(super) struct Index {
    pub relations: OnceLock<Vec<ObjectName>>,
    pub functions: OnceLock<Vec<ObjectName>>,
    pub prefix: OnceLock<PrefixIndex>,
}

// Most catalog identifiers are already lowercase. Store a second copy only
// for mixed-case names, and keep case conversion off the per-keypress path.
struct Name {
    text: Box<str>,
    lower: Option<Box<str>>,
}

impl Name {
    fn new(text: String) -> Self {
        let lower = text.to_lowercase();
        Self {
            lower: (lower != text).then(|| lower.into_boxed_str()),
            text: text.into_boxed_str(),
        }
    }

    fn folded(&self) -> &str {
        self.lower.as_deref().unwrap_or(&self.text)
    }
}

pub(super) struct ObjectName {
    name: Name,
    pub initials: Box<str>,
}

impl ObjectName {
    pub fn new(settings: &Settings, text: String) -> Self {
        let text = settings.casing.get(&text).cloned().unwrap_or(text);
        Self {
            initials: settings.initials(&text).to_lowercase().into_boxed_str(),
            name: Name::new(text),
        }
    }

    pub fn text(&self) -> &str {
        &self.name.text
    }

    pub fn folded(&self) -> &str {
        self.name.folded()
    }
}

pub(super) struct PrefixIndex(Vec<Name>);

impl PrefixIndex {
    pub fn new(cat: &Catalog) -> Self {
        let mut pool = WORDS
            .all_completions()
            .into_iter()
            .map(String::from)
            .collect::<Vec<_>>();
        pool.extend(cat.schemas.iter().map(|s| escape(s)));
        for relation in &cat.relations {
            pool.push(escape(&relation.name));
            pool.extend(relation.columns.iter().map(|c| escape(&c.name)));
        }
        pool.extend(cat.functions.iter().map(|f| escape(&f.func_name)));
        pool.extend(cat.datatypes.iter().map(|(_, t)| escape(t)));
        pool.sort_unstable();
        pool.dedup();
        let mut names: Vec<_> = pool.into_iter().map(Name::new).collect();
        names.sort_unstable_by(|a, b| a.folded().cmp(b.folded()));
        Self(names)
    }

    pub fn complete(
        &self,
        pattern: &str,
        range: Range<usize>,
        settings: &Settings,
    ) -> Vec<Candidate> {
        let start = self.0.partition_point(|name| name.folded() < pattern);
        let mut results: Vec<_> = self.0[start..]
            .iter()
            .take_while(|name| name.folded().starts_with(pattern))
            .map(|name| Candidate {
                replacement: range.clone(),
                value: settings.case(&name.text).to_owned(),
                display: None,
                description: None,
            })
            .collect();
        // The user may have overridden the casing of individual completions.
        results.sort_unstable_by(|a, b| a.value.cmp(&b.value));
        results
    }
}
