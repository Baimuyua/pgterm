//! Context-sensitive completion shared by the interactive editor and catalog refresher.
#![forbid(unsafe_code)]
mod casing;
mod catalog;
mod context;
mod history;
mod index;
mod joins;
mod names;
mod objects;
mod rank;
mod special;
pub use catalog::{Catalog, Relation};
use history::History;
use index::Index;
pub use names::Settings;
use pgterm_sql_literals::WORDS;
use pgterm_terminal::{Candidate, CompletionSource};
use rank::Matches;
use std::sync::{Arc, OnceLock, RwLock, RwLockWriteGuard};

#[derive(Default)]
struct State {
    catalog: Catalog,
    settings: Settings,
    history: History,
    named_queries: Vec<String>,
    formats: Vec<String>,
    commands: Vec<(String, String)>,
    index: Index,
    skip_defaults: OnceLock<Option<regex::RegexSet>>,
}

/// Clones share one snapshot. A failed refresh can leave the current catalog in place.
#[derive(Clone, Default)]
pub struct Completer(Arc<RwLock<State>>);

impl Completer {
    pub fn new(catalog: Catalog, settings: Settings) -> Self {
        Self(Arc::new(RwLock::new(State {
            catalog,
            settings,
            ..Default::default()
        })))
    }
    fn write(&self) -> RwLockWriteGuard<'_, State> {
        self.0.write().unwrap_or_else(|e| e.into_inner())
    }
    pub fn replace_catalog(&self, catalog: Catalog) {
        let mut state = self.write();
        state.catalog = catalog;
        state.index = Index::default();
    }
    /// Apply the same casing preference to query headers as to completion items.
    pub fn case(&self, name: &str) -> String {
        self.0
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .settings
            .case(name)
            .to_owned()
    }
    /// Read outside the write lock. Replace all names, including deletions.
    pub fn reload_casing(&self, path: &std::path::Path) -> std::io::Result<()> {
        let mut settings = Settings::default();
        match settings.load_casing(path) {
            Ok(()) => (),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
            Err(e) => return Err(e),
        }
        self.write().settings.casing = settings.casing;
        Ok(())
    }

    pub fn set_search_path(&self, schemas: Vec<String>) {
        self.write().catalog.search_path = schemas;
    }
    /// When changing databases retain SQL keyword preferences, but discard
    /// identifiers and objects learned from the previous connection.
    pub fn reset_catalog(&self) {
        let mut state = self.write();
        state.catalog = Catalog::default();
        state.index = Index::default();
        state.history.clear_names();
    }
    pub fn set_commands(&self, commands: Vec<(String, String)>) {
        self.write().commands = commands
    }
    pub fn set_formats(&self, formats: Vec<String>) {
        self.write().formats = formats
    }
    pub fn set_named_queries(&self, queries: Vec<String>) {
        self.write().named_queries = queries
    }
    pub fn record_query(&self, query: &str) {
        self.write().history.record(query, true)
    }
    pub fn load_history(&self, queries: &[String]) {
        let mut state = self.write();
        for query in queries.iter().rev().take(100) {
            state.history.record(query, false)
        }
    }

    /// Cursor and replacement ranges are UTF-8 byte offsets into the original line.
    pub fn complete(&self, line: &str, cursor: usize, smart: bool) -> Vec<Candidate> {
        let Some(before) = line.get(..cursor) else {
            return Vec::new();
        };
        let state = self.0.read().unwrap_or_else(|e| e.into_inner());
        let mut results = Matches::new(&state, before);
        if !smart {
            let pool = state
                .index
                .prefix
                .get_or_init(|| index::PrefixIndex::new(&state.catalog));
            return pool.complete(&results.pattern, results.range, &state.settings);
        } else if before.trim_start().starts_with('\\') {
            if let Some(candidates) = results.special(line, before) {
                return candidates;
            }
        } else if let Some(candidates) = results.sql(line, before) {
            return candidates;
        }
        results.finish()
    }
}

impl CompletionSource for Completer {
    fn suggest(&mut self, line: &str, cursor: usize, smart: bool) -> Vec<Candidate> {
        self.complete(line, cursor, smart)
    }
}
