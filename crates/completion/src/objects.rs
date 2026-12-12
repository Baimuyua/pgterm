use crate::{
    State, WORDS,
    index::ObjectName,
    names::{Settings, escape},
    rank::{Item, Matches},
};
use pgterm_sql_analysis::{
    meta::{FunctionMetadata, TableMetadata},
    tables::TableReference,
};
use std::collections::HashSet;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Usage {
    Expression,
    From,
    Special,
    Signature,
}

fn strip_cast(value: &str) -> &str {
    if let Some((s, cast)) = value.rsplit_once("::") {
        let ty = cast.strip_suffix("[]").unwrap_or(cast);
        if !ty.is_empty()
            && ty
                .chars()
                .all(|c| c.is_alphanumeric() || matches!(c, '_' | '.'))
        {
            return s;
        }
    }
    value
}
impl Settings {
    fn arguments(&self, f: &FunctionMetadata, usage: Usage, display: bool) -> String {
        let signature = usage == Usage::Signature;
        let call = !signature && !display;
        let template = match (signature, display) {
            (true, _) => &self.signature_arg_style,
            (false, true) => &self.call_arg_display_style,
            _ => &self.call_arg_style,
        };
        let args = f.args();
        if template.is_empty() || call && (args.len() < 2 || f.has_variadic() == Some(true)) {
            return "()".into();
        }
        let multiline = call && args.len() > self.call_arg_oneliner_max;
        let width = if multiline {
            args.iter()
                .map(|a| a.name.chars().count())
                .max()
                .unwrap_or(0)
        } else {
            0
        };
        let values: Vec<_> = args
            .iter()
            .enumerate()
            .map(|(i, a)| {
                let default = if a.has_default {
                    strip_cast(a.default.as_deref().unwrap_or("NULL"))
                } else {
                    ""
                };
                let name = self.case(&a.name);
                template
                    .replace("{arg_name: <{max_arg_len}}", &format!("{name:<width$}"))
                    .replace("{arg_name}", name)
                    .replace("{arg_type}", a.datatype.as_deref().unwrap_or("None"))
                    .replace("{arg_default}", default)
                    .replace("{arg_num}", &(i + 1).to_string())
                    .replace("{max_arg_len}", &width.to_string())
            })
            .filter(|s| !s.is_empty())
            .collect();
        if multiline {
            format!("(\n    {}\n)", values.join(",\n    "))
        } else {
            format!("({})", values.join(", "))
        }
    }
}

impl State {
    fn prefix(&self, schema: &str, parent: Option<&str>) -> Option<String> {
        let visible = self.catalog.search_path.iter().any(|s| s == schema);
        if let Some(parent) = parent {
            return (schema == parent).then(String::new);
        }
        if !visible && self.settings.search_path_filter {
            return None;
        }
        Some(if visible {
            String::new()
        } else {
            format!("{}.", self.settings.case(&escape(schema)))
        })
    }
    fn object(
        &self,
        kind: &'static str,
        prefix: &str,
        name: &str,
        refs: Option<&[TableReference]>,
        func: Option<(&FunctionMetadata, Usage)>,
    ) -> Item {
        let settings = &self.settings;
        let alias = refs
            .filter(|_| settings.generate_aliases)
            .map(|refs| format!(" {}", settings.alias(name, refs)))
            .unwrap_or_default();
        let render = |display| {
            let args = func
                .filter(|(_, usage)| *usage != Usage::Special)
                .map(|(f, u)| settings.arguments(f, u, display))
                .unwrap_or_default();
            format!("{prefix}{name}{args}{alias}")
        };
        Item {
            value: render(false),
            display: func.map(|_| render(true)),
            kind,
            unqualified: prefix.is_empty(),
            ..Item::default()
        }
    }
}

impl Matches<'_> {
    pub fn keywords(&mut self, prev: &str) {
        let lower = match self.state.settings.keyword_casing.as_str() {
            "auto" => self
                .word
                .chars()
                .next_back()
                .is_some_and(char::is_lowercase),
            "lower" => true,
            _ => false,
        };
        let mut add = |keyword: &String| {
            self.add(
                Item::new(
                    if lower {
                        keyword.to_lowercase()
                    } else {
                        keyword.to_uppercase()
                    },
                    "keyword",
                )
                .strict(),
            )
        };
        if let Some(options) = WORDS
            .keywords
            .get(prev)
            .filter(|options| !options.is_empty())
        {
            options.iter().for_each(&mut add)
        } else {
            WORDS.keywords.keys().for_each(add)
        }
    }
    pub fn schemas(&mut self, quoted: bool) {
        for schema in &self.state.catalog.schemas {
            if !self.word.starts_with("pg_") && schema.starts_with("pg_") {
                continue;
            }
            let name = if quoted {
                format!("'{}'", schema.replace('\'', "''"))
            } else {
                escape(schema)
            };
            self.add(Item::new(name, "schema"));
        }
    }
    pub fn relations(
        &mut self,
        parent: Option<&str>,
        view: Option<bool>,
        refs: Option<&[TableReference]>,
        local: &[TableMetadata],
    ) {
        let hidden = |name: &str| {
            parent.is_none() && !self.word.starts_with("pg_") && name.starts_with("pg_")
        };
        let relations = &self.state.catalog.relations;
        let names = self.state.index.relations.get_or_init(|| {
            relations
                .iter()
                .map(|rel| ObjectName::new(&self.state.settings, escape(&rel.name)))
                .collect()
        });
        for (rel, name) in relations.iter().zip(names) {
            if view.is_some_and(|v| v != rel.view) || hidden(&rel.name) {
                continue;
            }
            let Some(score) = self.object_score(name) else {
                continue;
            };
            let Some(prefix) = self.state.prefix(&rel.schema, parent) else {
                continue;
            };
            self.add_scored(
                self.state.object(
                    if rel.view { "view" } else { "table" },
                    &prefix,
                    name.text(),
                    refs,
                    None,
                ),
                score,
            );
        }
        for table in local {
            if !hidden(&table.name) {
                let name = ObjectName::new(&self.state.settings, table.name.clone());
                if let Some(score) = self.object_score(&name) {
                    self.add_scored(
                        self.state.object("table", "", name.text(), refs, None),
                        score,
                    )
                }
            }
        }
    }
    pub fn functions(&mut self, parent: Option<&str>, usage: Usage, refs: &[TableReference]) {
        let mut seen = HashSet::new();
        let functions = &self.state.catalog.functions;
        let names = self.state.index.functions.get_or_init(|| {
            functions
                .iter()
                .map(|f| ObjectName::new(&self.state.settings, escape(&f.func_name)))
                .collect()
        });
        for (f, name) in functions.iter().zip(names) {
            if f.is_extension {
                continue;
            }
            let from = usage == Usage::From;
            if from && (f.is_aggregate || f.is_window) {
                continue;
            }
            if !(f.is_public
                || parent == Some(f.schema_name.as_str())
                || (from && self.state.catalog.search_path.contains(&f.schema_name)))
            {
                continue;
            }
            let Some(prefix) = self.state.prefix(&f.schema_name, parent) else {
                continue;
            };
            let Some(score) = self.object_score(name) else {
                continue;
            };
            let item = self.state.object(
                "function",
                &prefix,
                name.text(),
                from.then_some(refs),
                Some((f, usage)),
            );
            if seen.insert((item.value.clone(), item.display.clone())) {
                self.add_scored(item, score)
            }
        }
        if parent.is_none() && usage == Usage::Expression {
            for builtin in &WORDS.functions {
                self.add(Item::new(builtin, "function").strict())
            }
        }
    }
    pub fn datatypes(&mut self, parent: Option<&str>) {
        for (schema, ty) in &self.state.catalog.datatypes {
            let Some(prefix) = self.state.prefix(schema, parent) else {
                continue;
            };
            let name = ObjectName::new(&self.state.settings, escape(ty));
            if let Some(score) = self.object_score(&name) {
                self.add_scored(
                    self.state
                        .object("datatype", &prefix, name.text(), None, None),
                    score,
                );
            }
        }
        if parent.is_none() {
            for name in &WORDS.datatypes {
                self.add(Item::new(name, "datatype").strict())
            }
        }
    }
}
