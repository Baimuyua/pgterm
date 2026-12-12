//! PostgreSQL catalog rows and the metadata used by the completion engine.

use serde::{Deserialize, Serialize};
use std::fmt;

#[derive(Clone, Debug, Eq, PartialEq, Hash, Serialize, Deserialize)]
pub struct ForeignKey {
    pub parentschema: String,
    pub parenttable: String,
    pub parentcolumn: String,
    pub childschema: String,
    pub childtable: String,
    pub childcolumn: String,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct ColumnMetadata {
    pub name: String,
    pub datatype: Option<String>,
    #[serde(default)]
    pub foreignkeys: Vec<ForeignKey>,
    pub default: Option<String>,
    // A column can have an explicit NULL default.
    #[serde(default)]
    pub has_default: bool,
}

impl ColumnMetadata {
    pub fn new(name: impl Into<String>, datatype: Option<String>) -> Self {
        Self {
            name: name.into(),
            datatype,
            ..Self::default()
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct TableMetadata {
    pub name: String,
    pub columns: Vec<ColumnMetadata>,
}

/// Split pg_get_expr(proargdefaults, 0) exactly as pgcli does. Only quotes
/// protect commas; nested expressions and dollar quotes have no special role.
pub fn parse_defaults(raw: Option<&str>) -> impl Iterator<Item = &str> {
    raw.filter(|s| !s.is_empty()).into_iter().flat_map(|s| {
        let mut quote = None;
        s.split(move |ch| match ch {
            '\'' | '"' => {
                if quote == Some(ch) {
                    quote = None;
                } else if quote.is_none() {
                    quote = Some(ch);
                }
                false
            }
            ',' => quote.is_none(),
            _ => false,
        })
        .map(|item| item.trim_start_matches(' '))
    })
}

/// Input columns in the order selected by PGExecute.functions. Older servers
/// can return NULL in place of the argument types, modes or defaults.
#[derive(Clone, Debug, Default, Deserialize)]
pub struct FunctionRow {
    pub schema_name: String,
    pub func_name: String,
    pub arg_names: Option<Vec<String>>,
    pub arg_types: Option<Vec<Option<String>>>,
    pub arg_modes: Option<Vec<String>>,
    pub return_type: String,
    pub is_aggregate: bool,
    pub is_window: bool,
    pub is_set_returning: bool,
    pub is_extension: Option<bool>,
    pub arg_defaults: Option<String>,
}

/// Comparable, hashable function signature for the completion argument cache.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Hash, Serialize)]
pub struct FunctionMetadata {
    pub schema_name: String,
    pub func_name: String,
    pub arg_modes: Option<Vec<String>>,
    pub arg_names: Option<Vec<String>>,
    pub arg_types: Option<Vec<Option<String>>>,
    pub arg_defaults: Vec<String>,
    pub return_type: String,
    pub is_aggregate: bool,
    pub is_window: bool,
    pub is_set_returning: bool,
    pub is_extension: bool,
    pub is_public: bool,
}

impl From<FunctionRow> for FunctionMetadata {
    fn from(row: FunctionRow) -> Self {
        let arg_modes = row.arg_modes.filter(|m| !m.is_empty());
        let arg_names = row.arg_names.filter(|n| !n.is_empty());
        let arg_types = row.arg_types.filter(|t| !t.is_empty()).or_else(|| {
            arg_modes
                .as_ref()
                .or(arg_names.as_ref())
                .map(|v| vec![None; v.len()])
        });
        let stripped = row
            .return_type
            .trim_matches(|ch: char| ch.is_whitespace() || ('\u{1c}'..='\u{1f}').contains(&ch));
        Self {
            is_public: row.schema_name == "public",
            schema_name: row.schema_name,
            func_name: row.func_name,
            arg_names,
            arg_types,
            arg_modes,
            return_type: stripped.to_owned(),
            is_aggregate: row.is_aggregate,
            is_window: row.is_window,
            is_set_returning: row.is_set_returning,
            is_extension: row.is_extension.unwrap_or_default(),
            arg_defaults: parse_defaults(row.arg_defaults.as_deref())
                .map(str::to_owned)
                .collect(),
        }
    }
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub struct MissingArgumentNames;

impl fmt::Display for MissingArgumentNames {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("TypeError: 'NoneType' object is not iterable")
    }
}

impl std::error::Error for MissingArgumentNames {}

impl FunctionMetadata {
    pub fn has_variadic(&self) -> Option<bool> {
        self.arg_modes
            .as_ref()
            .map(|modes| modes.iter().any(|mode| mode == "v"))
    }

    fn columns(&self, modes: &[&str]) -> Vec<ColumnMetadata> {
        // zip() truncates a partially populated catalog row at the shortest array.
        let names = self.arg_names.as_deref().unwrap_or_default();
        let types = self.arg_types.as_deref().unwrap_or_default();
        let arg_modes = self.arg_modes.as_deref();
        names
            .iter()
            .zip(types)
            .enumerate()
            .filter_map(|(i, (name, ty))| {
                let mode = match arg_modes {
                    None => "i",
                    Some(m) => m.get(i)?.as_str(),
                };
                modes
                    .contains(&mode)
                    .then(|| ColumnMetadata::new(name, ty.clone()))
            })
            .collect()
    }

    pub fn args(&self) -> Vec<ColumnMetadata> {
        let mut args = self.columns(&["i", "b", "v"]);
        // Defaults are aligned to the last input arguments, skipping OUT columns.
        for (arg, value) in args.iter_mut().rev().zip(self.arg_defaults.iter().rev()) {
            arg.has_default = true;
            arg.default = Some(value.clone());
        }
        args
    }

    pub fn fields(&self) -> Result<Vec<ColumnMetadata>, MissingArgumentNames> {
        if self.return_type.eq_ignore_ascii_case("void") {
            return Ok(Vec::new());
        }
        if self.arg_modes.is_none() {
            return Ok(vec![ColumnMetadata::new(
                &self.func_name,
                Some(self.return_type.clone()),
            )]);
        }
        if self.arg_names.is_none() {
            return Err(MissingArgumentNames);
        }
        Ok(self.columns(&["o", "b", "t"]))
    }
}
