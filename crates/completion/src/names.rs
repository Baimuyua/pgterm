use crate::WORDS;
use pgterm_sql_analysis::tables::TableReference;
use serde::Deserialize;
use std::{
    collections::{HashMap, HashSet},
    fs, io,
    path::Path,
    sync::LazyLock,
};

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub generate_aliases: bool,
    pub search_path_filter: bool,
    pub qualify_columns: String,
    pub asterisk_column_order: String,
    pub keyword_casing: String,
    pub alias_map: HashMap<String, String>,
    pub casing: HashMap<String, String>,
    pub call_arg_oneliner_max: usize,
    pub signature_arg_style: String,
    pub call_arg_style: String,
    pub call_arg_display_style: String,
    pub insert_col_skip_patterns: Vec<String>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            generate_aliases: false,
            search_path_filter: false,
            qualify_columns: "if_more_than_one_table".into(),
            asterisk_column_order: "table_order".into(),
            keyword_casing: "upper".into(),
            alias_map: HashMap::new(),
            casing: HashMap::new(),
            call_arg_oneliner_max: 2,
            signature_arg_style: "{arg_name} {arg_type}".into(),
            call_arg_style: "{arg_name: <{max_arg_len}} := {arg_default}".into(),
            call_arg_display_style: "{arg_name}".into(),
            insert_col_skip_patterns: vec![r"^now\(\)$".into(), r"^nextval\(".into()],
        }
    }
}

impl Settings {
    pub fn load_alias_map(&mut self, path: &Path) -> io::Result<()> {
        let json = fs::read_to_string(path).map_err(|err| {
            if err.kind() == io::ErrorKind::NotFound {
                io::Error::new(
                    err.kind(),
                    format!(
                        "Cannot read alias_map_file - {} does not exist",
                        path.display()
                    ),
                )
            } else {
                err
            }
        })?;
        self.alias_map =
            serde_json::from_str(json.trim_start_matches('\u{feff}')).map_err(|_| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!(
                        "Cannot read alias_map_file - {} is not valid json",
                        path.display()
                    ),
                )
            })?;
        Ok(())
    }

    pub fn load_casing(&mut self, path: &Path) -> io::Result<()> {
        let data = fs::read_to_string(path)?;
        self.casing = data
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .map(|s| (s.to_lowercase(), s.to_owned()))
            .collect();
        Ok(())
    }

    pub(crate) fn case<'a>(&'a self, name: &'a str) -> &'a str {
        self.casing.get(name).map_or(name, String::as_str)
    }
    pub(crate) fn initials(&self, name: &str) -> String {
        if let Some(alias) = self.alias_map.get(name) {
            return alias.clone();
        }
        let capitals: String = name.chars().filter(|c| c.is_uppercase()).collect();
        if capitals.is_empty() {
            name.split('_').filter_map(|s| s.chars().next()).collect()
        } else {
            capitals
        }
    }
    pub(crate) fn alias(&self, name: &str, tables: &[TableReference]) -> String {
        let name = self.case(name);
        let base = if self.generate_aliases {
            self.initials(unquote(name))
        } else {
            name.into()
        };
        let taken = |alias: &str| {
            tables
                .iter()
                .any(|t| normalize(&t.reference()) == normalize(alias))
        };
        if !taken(&base) {
            return base;
        }
        for n in 2.. {
            let candidate = if base.starts_with('"') {
                format!("\"{}{n}\"", unquote(&base))
            } else {
                format!("{base}{n}")
            };
            if !taken(&candidate) {
                return candidate;
            }
        }
        unreachable!()
    }
}

pub(crate) fn normalize(name: &str) -> String {
    if name.starts_with('"') {
        unquote(name).into()
    } else {
        name.to_lowercase()
    }
}
pub(crate) fn unquote(name: &str) -> &str {
    name.strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .unwrap_or(name)
}
pub(crate) fn escape(name: &str) -> String {
    static RESERVED: LazyLock<HashSet<&str>> = LazyLock::new(|| {
        WORDS
            .reserved
            .iter()
            .chain(&WORDS.functions)
            .map(String::as_str)
            .collect()
    });
    if name.is_empty()
        || (name
            .as_bytes()
            .first()
            .is_some_and(|b| b.is_ascii_lowercase() || *b == b'_')
            && name
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'$'))
            && !RESERVED.contains(name.to_uppercase().as_str()))
    {
        name.into()
    } else {
        format!("\"{}\"", name.replace('"', "\"\""))
    }
}
