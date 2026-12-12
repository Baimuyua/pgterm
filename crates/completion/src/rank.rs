use crate::{State, index::ObjectName, names::unquote};
use pgterm_sql_analysis::utils::{WordCharacters, last_word};
use pgterm_terminal::Candidate;
use std::{cmp::Reverse, ops::Range};

#[derive(Default)]
pub(crate) struct Item {
    pub value: String,
    pub display: Option<String>,
    pub synonyms: Vec<String>,
    pub kind: &'static str,
    pub description: Option<String>,
    pub priority: usize,
    pub unqualified: bool,
    pub strict: bool,
}

impl Item {
    pub fn new(value: impl Into<String>, kind: &'static str) -> Self {
        Self {
            value: value.into(),
            kind,
            ..Default::default()
        }
    }
    pub fn strict(mut self) -> Self {
        self.strict = true;
        self
    }
}

pub(super) type Score = (u8, Reverse<usize>, Reverse<usize>);
fn score(pattern: &str, name: &str, strict: bool) -> Option<Score> {
    score_folded(pattern, &name.to_lowercase(), strict)
}

fn score_folded(pattern: &str, lower: &str, strict: bool) -> Option<Score> {
    if pattern.len() > lower.len() {
        return None;
    }
    if strict {
        return lower
            .starts_with(pattern)
            .then_some((0, Reverse(0), Reverse(0)));
    }
    if lower
        .strip_prefix(pattern)
        .is_some_and(|s| s.is_empty() || s.starts_with(' '))
    {
        return Some((2, Reverse(0), Reverse(1)));
    }
    if pattern.is_empty() {
        return Some((1, Reverse(0), Reverse(0)));
    }
    // Equivalent to the first non-greedy regex match, also for Unicode identifiers.
    let mut offset = 0;
    for line in unquote(lower).split('\n') {
        let mut remaining = pattern.chars().peekable();
        let mut start = None;
        for (pos, c) in line.chars().enumerate() {
            if remaining.peek() == Some(&c) {
                let start = *start.get_or_insert(pos);
                remaining.next();
                if remaining.peek().is_none() {
                    return Some((1, Reverse(pos - start + 1), Reverse(offset + start)));
                }
            }
        }
        offset += line.chars().count() + 1;
    }
    None
}

#[derive(Eq, PartialEq, Ord, PartialOrd)]
struct Priority(Score, usize, usize, usize, bool, Reverse<String>, String);

pub(crate) struct Matches<'a> {
    pub state: &'a State,
    pub word: &'a str,
    pub(super) pattern: String,
    pub range: Range<usize>,
    ranked: Vec<(Priority, Candidate)>,
}

impl<'a> Matches<'a> {
    pub fn new(state: &'a State, before: &'a str) -> Self {
        let word = last_word(before, WordCharacters::MostPunctuations);
        Self {
            state,
            word,
            pattern: word.strip_prefix('"').unwrap_or(word).to_lowercase(),
            range: before.len() - word.len()..before.len(),
            ranked: Vec::new(),
        }
    }
    pub fn object_score(&self, name: &ObjectName) -> Option<Score> {
        score_folded(&self.pattern, name.folded(), false).max(score_folded(
            &self.pattern,
            &name.initials,
            false,
        ))
    }

    pub fn add(&mut self, item: Item) {
        let rank = |s: &str| score(&self.pattern, s, item.strict);
        let best = if item.synonyms.is_empty() {
            rank(&item.value)
        } else {
            item.synonyms.iter().filter_map(|s| rank(s)).max()
        };
        if let Some(best) = best {
            self.add_scored(item, best);
        }
    }

    pub fn add_scored(&mut self, item: Item, best: Score) {
        let kind = [
            "keyword",
            "function",
            "view",
            "table",
            "datatype",
            "database",
            "schema",
            "column",
            "table alias",
            "join",
            "name join",
            "fk join",
            "table format",
        ]
        .iter()
        .position(|s| *s == item.kind)
        .map_or(0, |v| v + 1);
        let settings = &self.state.settings;
        let value = settings.case(&item.value).to_owned();
        let display = item
            .display
            .map(|s| settings.case(&s).to_owned())
            .filter(|d| d != &value);
        let count = self.state.history.count(&value, item.strict);
        let lexical = unquote(&item.value.to_lowercase()).replace([' ', '_'], "\0");
        let priority = Priority(
            best,
            kind,
            item.priority,
            count,
            item.unqualified,
            Reverse(lexical),
            item.value,
        );
        let description = item
            .description
            .or_else(|| (!item.kind.is_empty()).then(|| item.kind.into()))
            .map(|s| {
                if s.chars().count() > 50 {
                    s.chars().take(47).collect::<String>() + "..."
                } else {
                    s
                }
            });
        self.ranked.push((
            priority,
            Candidate {
                replacement: self.range.clone(),
                value,
                display,
                description,
            },
        ));
    }
    pub fn finish(mut self) -> Vec<Candidate> {
        self.ranked.sort_by(|a, b| b.0.cmp(&a.0));
        self.ranked.into_iter().map(|(_, c)| c).collect()
    }
}
