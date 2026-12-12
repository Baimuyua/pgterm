use crate::{
    names::{normalize, unquote},
    objects::Usage,
    rank::{Item, Matches},
};
use pgterm_sql_analysis::{
    ctes::isolate_query_ctes,
    lexer::{Kind, Token, tokens},
    meta::TableMetadata,
    tables::{TableReference, extract_tables},
    utils::{WordCharacters, last_word},
};
use pgterm_terminal::Candidate;
use std::collections::HashSet;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Columns {
    Expression,
    Insert,
    Using,
    Plain,
}

fn current_statement<'a>(mut full: &'a str, mut before: &'a str) -> (&'a str, &'a str) {
    // A dollar-quoted function body has its own statement boundaries.
    loop {
        let mut start = 0;
        let mut stop = full.len();
        let mut nested = false;
        for t in tokens(full) {
            if t.is(";") {
                if t.end <= before.len() {
                    start = t.end
                } else {
                    stop = t.start;
                    break;
                }
            } else if t.text.starts_with('$')
                && let Some(end) = t.text[1..].find('$')
            {
                let width = end + 2;
                if t.start + width <= before.len()
                    && before.len() < t.end.saturating_sub(width)
                    && t.text.ends_with(&t.text[..width])
                {
                    start = t.start + width;
                    stop = t.end - width;
                    nested = true;
                    break;
                }
            }
        }
        full = &full[start..stop];
        before = &before[start..];
        if !nested {
            return (full, before);
        }
    }
}

fn trailing_clause<'a>(tokens: &[Token<'a>]) -> &'a str {
    for t in tokens.iter().rev() {
        if t.is("(") || t.is_keyword() && !["AND", "OR", "NOT", "BETWEEN"].iter().any(|op| t.is(op))
        {
            return t.text;
        }
    }
    ""
}

fn relevant(tokens: &[Token<'_>]) -> String {
    let Some((last, rest)) = tokens.split_last() else {
        return String::new();
    };
    let prev = trailing_clause(rest);
    // sqlparse groups the entire WHERE expression. Its last meaningful
    // keyword may lie before an operator or a finished function call.
    let in_where = tokens
        .iter()
        .rev()
        .find(|t| {
            t.is_dml()
                || [
                    "WHERE",
                    "FROM",
                    "GROUP BY",
                    "ORDER BY",
                    "HAVING",
                    "LIMIT",
                    "RETURNING",
                ]
                .iter()
                .any(|s| t.is(s))
        })
        .is_some_and(|t| t.is("WHERE"));
    if in_where && !last.is("::") {
        if prev.eq_ignore_ascii_case("FUNCTION") || last.is("FUNCTION") {
            return "FUNCTION".into();
        }
        if !last.is("(") && !last.is("AS") {
            return "WHERE".into();
        }
    }
    if last.is("(") && rest.last().is_some_and(|t| t.is("AS")) && tokens[0].is("WITH") {
        return "TYPE".into();
    }
    if [",", "=", "AND", "OR"].iter().any(|op| last.is(op)) {
        return prev.to_uppercase();
    }
    if last.kind == Kind::Word && !last.is_keyword() || last.kind == Kind::QuotedIdentifier {
        return match prev.to_uppercase().as_str() {
            "(" => "TYPE",
            "WHERE" => "WHERE",
            _ => "KEYWORD",
        }
        .into();
    }
    if !last.is_keyword() && !matches!(last.text, "(" | "::") {
        return "KEYWORD".into();
    }
    last.text
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_uppercase()
}

impl Matches<'_> {
    pub fn sql(&mut self, full: &str, before: &str) -> Option<Vec<Candidate>> {
        let (full, before) = current_statement(full, before);
        let Ok(stmt) = isolate_query_ctes(full, before) else {
            return Some(Vec::new());
        };
        let before = &stmt.text_before_cursor;
        let word = last_word(before, WordCharacters::ManyPunctuations);
        let prefix = &before[..before.len() - word.len()];
        let raw_parent = word
            .rsplit_once('.')
            .map(|(s, _)| s)
            .filter(|s| !s.is_empty());
        let schema = raw_parent.map(normalize);
        let schema = schema.as_deref();
        let parent = raw_parent.map(unquote);
        let tokens: Vec<_> = tokens(prefix)
            .filter(|t| !matches!(t.kind, Kind::Whitespace | Kind::Comment | Kind::Hint))
            .collect();
        let mut clause = relevant(&tokens);
        let insert = tokens.first().is_some_and(|t| t.is("INSERT"));
        let refs = |sql: &str| {
            extract_tables(sql)
                .into_iter()
                .skip(usize::from(insert))
                .collect::<Vec<_>>()
        };
        let locals = &stmt.local_tables;
        let tables = || refs(&stmt.full_text);
        let last = tokens.last().map_or("", |t| t.text);
        let prior = |name: &str| tokens.iter().rev().nth(1).is_some_and(|t| t.is(name));
        let mut columns = None;
        if clause == "(" {
            let open = tokens.iter().rposition(|t| t.is("(")).unwrap_or(0);
            if open > 0 && tokens[open - 1].is("USING") {
                return self.columns(&refs(prefix), locals, Columns::Using, None);
            } else if insert
                && open > 0
                && tokens[..open].iter().any(|t| t.is("INTO"))
                && !tokens[..open]
                    .iter()
                    .any(|t| t.is("SELECT") || t.is("VALUES"))
            {
                let targets = extract_tables(prefix);
                return self.columns(
                    &targets[..targets.len().min(1)],
                    locals,
                    Columns::Insert,
                    None,
                );
            } else if prior("EXISTS")
                || open > 0
                    && tokens[open - 1].end < tokens[open].start
                    && !tokens[..open].iter().any(|t| t.is("WHERE"))
            {
                self.keywords("");
                return None;
            }
        }
        let allowed = matches!(last.to_uppercase().as_str(), "ON" | "AND" | "OR");
        let is_join = clause.ends_with("JOIN");
        if clause == "TYPE"
            && !tokens
                .iter()
                .any(|t| t.token_type() == "Keyword.DDL" || t.is("("))
        {
            clause = "SELECT".to_owned()
        }
        match clause.as_str() {
            "" if !tokens.is_empty() => {}
            "" => {
                self.keywords("");
                self.commands()
            }
            "AS" => {}
            "SELECT" | "DISTINCT" | "WHERE" | "GROUP BY" | "ORDER BY" | "HAVING" | "(" | "ON" => {
                let on = clause == "ON";
                let all = if on { refs(prefix) } else { tables() };
                if let Some(parent) = parent {
                    let scoped: Vec<_> = all
                        .iter()
                        .filter(|t| {
                            t.alias.as_deref() == Some(parent)
                                || t.name == parent
                                || t.schema
                                    .as_ref()
                                    .is_some_and(|s| format!("{s}.{}", t.name) == parent)
                        })
                        .cloned()
                        .collect();
                    if let Some(result) = self.columns(&scoped, locals, Columns::Plain, raw_parent)
                    {
                        return Some(result);
                    }
                    self.relations(Some(parent), None, None, &[]);
                    self.functions(Some(parent), Usage::Expression, &[]);
                    if on && allowed && !scoped.is_empty() {
                        self.conditions(&all, scoped.last())
                    }
                } else if on {
                    for t in &all {
                        self.add(Item::new(t.reference(), "table alias"))
                    }
                    if allowed {
                        self.conditions(&all, None)
                    }
                } else {
                    if let Some(result) = self.columns(&all, locals, Columns::Expression, None) {
                        return Some(result);
                    }
                    self.functions(None, Usage::Expression, &[]);
                    self.keywords(&clause);
                }
            }
            "SET" if tokens.len() > 1 => columns = Some(Columns::Plain),
            "COLUMN" => columns = Some(Columns::Plain),
            "COPY" | "UPDATE" | "INTO" | "DESCRIBE" | "TRUNCATE" | "TABLE" | "VIEW" | "FROM" => {
                if schema.is_none() {
                    self.schemas(false)
                }
                if clause == "FROM" {
                    let refs = extract_tables(prefix);
                    self.relations(schema, None, Some(&refs), locals);
                    self.functions(schema, Usage::From, &refs);
                } else {
                    self.relations(
                        schema,
                        match clause.as_str() {
                            "TABLE" | "TRUNCATE" => Some(false),
                            "VIEW" => Some(true),
                            _ => None,
                        },
                        None,
                        &[],
                    );
                }
            }
            _ if is_join => {
                if schema.is_none() {
                    self.schemas(false)
                }
                let aliases = extract_tables(prefix);
                self.relations(schema, None, Some(&aliases), locals);
                self.functions(schema, Usage::From, &aliases);
                if !matches!(clause.as_str(), "CROSS JOIN" | "NATURAL JOIN")
                    && last.to_uppercase().ends_with("JOIN")
                {
                    self.joins(&refs(prefix), schema)
                }
            }
            "FUNCTION" => {
                if ["DROP", "ALTER", "CREATE", "CREATE OR REPLACE"]
                    .iter()
                    .any(|k| prior(k))
                {
                    if schema.is_none() {
                        self.schemas(false)
                    }
                    self.functions(schema, Usage::Signature, &[])
                }
            }
            "C" | "USE" | "TEMPLATE" | "DATABASE" => self.databases(),
            "SCHEMA" | "TO" => self.schemas(clause == "SCHEMA" && prior("SET")),
            "::" | "TYPE" => {
                self.datatypes(schema);
                self.relations(schema, Some(false), None, &[]);
                if schema.is_none() {
                    self.schemas(false)
                }
            }
            _ => self.keywords(&clause),
        }
        if let Some(mode) = columns {
            return self.columns(&tables(), locals, mode, None);
        }
        None
    }

    fn columns(
        &mut self,
        refs: &[TableReference],
        local: &[TableMetadata],
        mode: Columns,
        parent: Option<&str>,
    ) -> Option<Vec<Candidate>> {
        let config = &self.state.settings;
        let qualify = mode == Columns::Expression
            && match config.qualify_columns.as_str() {
                "always" => true,
                "never" => false,
                _ => refs.len() > 1,
            };
        let mut scope = self.state.scope(refs, local);
        if mode == Columns::Using {
            let last = refs.last()?.reference();
            let other: HashSet<_> = scope
                .iter()
                .filter(|t| t.reference != last)
                .flat_map(|t| t.columns.iter().map(|c| c.name.clone()))
                .collect();
            scope.retain(|t| t.reference == last);
            for t in &mut scope {
                t.columns.retain(|c| other.contains(&c.name))
            }
        }
        let star = self.word == "*";
        let skip = (star && mode == Columns::Insert)
            .then(|| {
                self.state
                    .skip_defaults
                    .get_or_init(|| {
                        regex::RegexSet::new(
                            config
                                .insert_col_skip_patterns
                                .iter()
                                .map(|p| format!("^(?:{p})")),
                        )
                        .ok()
                    })
                    .as_ref()
            })
            .flatten();
        let mut expansion = Vec::new();
        for t in &mut scope {
            if star && config.asterisk_column_order == "alphabetic" {
                t.columns.sort_by(|a, b| a.name.cmp(&b.name))
            }
            for c in &t.columns {
                let name = config.case(&c.name);
                let value = if qualify {
                    format!("{}.{name}", t.reference)
                } else {
                    name.into()
                };
                if star {
                    if c.has_default
                        && skip
                            .as_ref()
                            .is_some_and(|re| re.is_match(c.default.as_deref().unwrap_or("")))
                    {
                        continue;
                    }
                    expansion.push(value)
                } else {
                    self.add(Item {
                        synonyms: vec![c.name.clone(), config.initials(name)],
                        ..Item::new(value, "column")
                    })
                }
            }
        }
        if star {
            let sep = parent
                .filter(|_| refs.len() == 1)
                .map_or_else(|| ", ".to_owned(), |p| format!(", {p}."));
            return Some(vec![Candidate {
                replacement: self.range.clone(),
                value: expansion.join(&sep),
                display: Some("*".into()),
                description: Some("columns".into()),
            }]);
        }
        None
    }
}
