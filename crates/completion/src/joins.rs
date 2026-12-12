//! Query scope, foreign-key joins, and same-name/type join conditions.
use crate::{
    State,
    names::{escape, normalize},
    rank::{Item, Matches},
};
use pgterm_sql_analysis::{
    meta::{ColumnMetadata, TableMetadata},
    tables::TableReference,
};
use std::collections::HashSet;

pub(crate) struct Scoped {
    pub schema: String,
    pub name: String,
    pub reference: String,
    pub columns: Vec<ColumnMetadata>,
    pub explicit: bool,
    pub position: usize,
}

impl State {
    pub fn scope(&self, refs: &[TableReference], local: &[TableMetadata]) -> Vec<Scoped> {
        let mut tables = Vec::new();
        for (position, t) in refs.iter().enumerate() {
            if t.schema.is_none()
                && let Some(cte) = local
                    .iter()
                    .rfind(|c| normalize(&c.name) == normalize(&t.name))
            {
                tables.push(Scoped {
                    schema: String::new(),
                    name: t.name.clone(),
                    reference: t.reference(),
                    columns: cte.columns.clone(),
                    explicit: false,
                    position,
                });
                continue;
            }
            let schemas = t
                .schema
                .as_ref()
                .map(std::slice::from_ref)
                .unwrap_or(&self.catalog.search_path);
            for schema in schemas {
                let columns = if t.is_function {
                    self.catalog
                        .functions
                        .iter()
                        .filter(|f| f.schema_name == *schema && f.func_name == t.name)
                        .flat_map(|f| f.fields().unwrap_or_default())
                        .collect()
                } else if let Some(rel) = self
                    .catalog
                    .relations
                    .iter()
                    .find(|r| r.schema == *schema && r.name == t.name)
                {
                    rel.columns
                        .iter()
                        .map(|c| ColumnMetadata {
                            name: escape(&c.name),
                            ..c.clone()
                        })
                        .collect::<Vec<_>>()
                } else {
                    continue;
                };
                let reference = t.alias.clone().unwrap_or_else(|| escape(&t.name));
                tables.push(Scoped {
                    schema: schema.clone(),
                    name: t.name.clone(),
                    reference,
                    columns,
                    explicit: t.schema.is_some(),
                    position,
                });
            }
        }
        tables
    }
}

struct Endpoint<'a> {
    schema: &'a str,
    table: &'a str,
    column: &'a str,
}
impl Endpoint<'_> {
    fn belongs_to(&self, t: &Scoped) -> bool {
        self.schema == t.schema && self.table == t.name
    }
}

fn edges<'a>(state: &'a State, t: &Scoped) -> Vec<(Endpoint<'a>, Endpoint<'a>)> {
    let mut edges = Vec::new();
    for fk in &state.catalog.foreignkeys {
        let parent = || Endpoint {
            schema: &fk.parentschema,
            table: &fk.parenttable,
            column: &fk.parentcolumn,
        };
        let child = || Endpoint {
            schema: &fk.childschema,
            table: &fk.childtable,
            column: &fk.childcolumn,
        };
        if parent().belongs_to(t) {
            edges.push((parent(), child()))
        }
        if child().belongs_to(t) {
            edges.push((child(), parent()))
        }
    }
    edges
}

impl Matches<'_> {
    pub fn joins(&mut self, refs: &[TableReference], schema: Option<&str>) {
        let scope = self.state.scope(refs, &[]);
        let config = &self.state.settings;
        for table in &scope {
            for (right, left) in edges(self.state, table) {
                if schema.is_some_and(|s| s != left.schema) {
                    continue;
                }
                let tbl = escape(left.table);
                let name = config.case(&tbl);
                let alias = config.generate_aliases
                    || refs
                        .iter()
                        .any(|r| normalize(&r.reference()) == normalize(&tbl));
                let lref = if alias {
                    config.alias(&tbl, refs)
                } else {
                    name.into()
                };
                let label = if alias {
                    format!("{name} {lref}")
                } else {
                    name.into()
                };
                let rhs = format!(
                    "{} = {}.{}",
                    config.case(&escape(left.column)),
                    table.reference,
                    config.case(&escape(right.column))
                );
                let join = format!("{label} ON {lref}.{rhs}");
                let shortcut = config.initials(name);
                let synonyms = vec![join.clone(), format!("{shortcut} ON {shortcut}.{rhs}")];
                let qualify = schema.is_none()
                    && (table.explicit && left.schema == right.schema
                        || left.schema != right.schema && left.schema != "public");
                let value = if qualify {
                    format!("{}.{join}", escape(left.schema))
                } else {
                    join
                };
                let repeated = scope
                    .iter()
                    .take(scope.len().saturating_sub(1))
                    .any(|t| left.belongs_to(t));
                self.add(Item {
                    priority: table.position * 2 + usize::from(!repeated),
                    synonyms,
                    ..Item::new(value, "join")
                });
            }
        }
    }
    pub fn conditions(&mut self, refs: &[TableReference], qualified: Option<&TableReference>) {
        let Some(target) = qualified.or_else(|| refs.last()) else {
            return;
        };
        let scope = self.state.scope(refs, &[]);
        let Some(left) = scope.iter().rfind(|s| s.reference == target.reference()) else {
            return;
        };
        let prefix = if qualified.is_some() {
            String::new()
        } else {
            format!("{}.", left.reference)
        };
        let mut seen = HashSet::new();
        let settings = &self.state.settings;
        let state = self.state;
        let mut add = |lcol: &str, right: &Scoped, rcol: &str, prio: usize, description: &str| {
            if left.reference == right.reference {
                return;
            }
            let value = format!(
                "{prefix}{} = {}.{}",
                settings.case(lcol),
                right.reference,
                settings.case(rcol)
            );
            if seen.insert(value.clone()) {
                self.add(Item {
                    description: Some(description.into()),
                    priority: prio + right.position,
                    ..Item::new(value, "join")
                });
            }
        };
        for (l, r) in edges(state, left) {
            for right in scope.iter().filter(|t| r.belongs_to(t)) {
                add(&escape(l.column), right, &escape(r.column), 2000, "fk join");
            }
        }
        for col in &left.columns {
            let priority = if matches!(
                col.datatype.as_deref(),
                Some("integer" | "smallint" | "bigint")
            ) {
                1000
            } else {
                0
            };
            for right in &scope {
                if right
                    .columns
                    .iter()
                    .any(|c| c.name == col.name && c.datatype == col.datatype)
                {
                    add(&col.name, right, &col.name, priority, "name join");
                }
            }
        }
    }
}
