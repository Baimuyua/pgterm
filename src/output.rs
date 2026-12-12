use std::borrow::Cow;
use unicode_width::UnicodeWidthStr;

mod aligned;
mod arrays;
mod colors;
pub use colors::Colors;
mod delimited;
mod json;
mod markup;
mod sql;
mod values;
mod vertical;

#[derive(Default)]
pub struct Table {
    pub title: String,
    pub headers: Vec<String>,
    pub types: Vec<u32>,
    pub rows: Vec<Vec<Option<String>>>,
    pub status: String,
}

pub const FORMATS: &[&str] = &[
    "vertical",
    "csv",
    "csv-tab",
    "csv-noheader",
    "csv-tab-noheader",
    "tsv",
    "tsv_noheader",
    "ascii",
    "ascii_escaped",
    "plain",
    "simple",
    "minimal",
    "grid",
    "fancy_grid",
    "pipe",
    "orgtbl",
    "psql",
    "psql_unicode",
    "rst",
    "github",
    "double",
    "mysql",
    "mysql_unicode",
    "mysql_heavy",
    "mediawiki",
    "html",
    "latex",
    "latex_booktabs",
    "textile",
    "moinmoin",
    "jira",
    "jsonl",
    "jsonl_escaped",
    "sql-insert",
    "sql-update",
    "sql-update-1",
    "sql-update-2",
];

pub struct Format<'a> {
    pub name: &'a str,
    pub null: &'a str,
    pub tuples: bool,
    pub expanded: bool,
    pub terminal_width: Option<usize>,
    pub max_field_width: Option<usize>,
    pub integer_format: &'a str,
    pub float_format: &'a str,
    pub date_formats: &'a [(String, String)],
}

impl Format<'_> {
    pub fn render(&self, table: &Table, sql: &str) -> String {
        self.render_styled(table, sql, None)
    }

    pub fn render_styled(&self, table: &Table, sql: &str, colors: Option<&Colors>) -> String {
        let colors = colors.filter(|_| !self.tuples);
        let name = if self.tuples {
            "plain"
        } else if self.expanded {
            "vertical"
        } else {
            self.name
        };
        let headers = if self.tuples { &[][..] } else { &table.headers };
        let mut body = match name {
            // Export formats use the database values, including the original NULLs.
            n if n.starts_with("sql-") => sql::sql_statements(table, name, sql),
            n if n.starts_with("jsonl") => json::json_lines(
                table,
                name == "jsonl_escaped",
                !self.float_format.is_empty(),
                self.null,
            ),
            "vertical" => self.vertical(table, colors),
            "csv" | "csv-tab" | "csv-noheader" | "csv-tab-noheader" | "tsv" | "tsv_noheader" => {
                self.delimited(table)
            }
            _ if headers.is_empty() && table.rows.is_empty() => String::new(),
            _ => {
                // Layout needs a second pass. Retain borrowed cells so that custom
                // date and number formatting only runs once per field.
                let headers: Vec<_> = headers.iter().map(|s| Cow::Borrowed(s.as_str())).collect();
                match name {
                    "html" | "latex" | "latex_booktabs" | "mediawiki" | "textile" | "moinmoin"
                    | "jira" => {
                        let rows: Vec<Vec<_>> = table
                            .rows
                            .iter()
                            .map(|r| self.cells(table, r).collect())
                            .collect();
                        markup::markup(&headers, &rows, name)
                    }
                    _ => {
                        // Retain borrowed values in one buffer instead of allocating per row.
                        let mut cells = Vec::with_capacity(
                            table.rows.len().saturating_mul(table.headers.len()),
                        );
                        for row in &table.rows {
                            cells.extend(self.cells(table, row));
                        }
                        let mut start = 0;
                        let rows: Vec<_> = table
                            .rows
                            .iter()
                            .map(|r| {
                                let end = start + r.len();
                                let row = &cells[start..end];
                                start = end;
                                row
                            })
                            .collect();
                        aligned::aligned(&headers, &rows, name, colors.map(|c| (c, table)))
                    }
                }
            }
        };
        if self.tuples {
            return body;
        }
        if name != "vertical"
            && !headers.is_empty()
            && self
                .terminal_width
                .is_some_and(|width| body.lines().next().is_some_and(|line| line.width() > width))
        {
            body = self.vertical(table, colors);
        }
        if !table.title.is_empty() {
            if !body.is_empty() {
                body.insert(0, '\n');
            }
            body.insert_str(0, &table.title);
        }
        if !table.status.is_empty() {
            if !body.is_empty() {
                body.push('\n');
            }
            body.push_str(&table.status);
        }
        body
    }

    fn cells<'a>(
        &'a self,
        table: &'a Table,
        row: &'a [Option<String>],
    ) -> impl Iterator<Item = Cow<'a, str>> {
        row.iter().enumerate().map(move |(i, cell)| {
            let Some(value) = cell.as_deref() else {
                return Cow::Borrowed(self.null);
            };
            let oid = table.types.get(i).copied().unwrap_or_default();
            let number = match oid {
                20 | 21 | 23 | 26 => self.integer_format,
                700 | 701 | 1700 => self.float_format,
                _ => "",
            };
            let formatted = if arrays::supported(oid) {
                arrays::render(
                    value,
                    oid,
                    if self.float_format.is_empty() {
                        arrays::Style::List
                    } else {
                        arrays::Style::Literal(self.null)
                    },
                )
            } else {
                values::format_number(value, number)
            }
            .or_else(|| {
                let column = table.headers.get(i).map(String::as_str).unwrap_or_default();
                let (_, spec) = self.date_formats.iter().find(|(name, _)| name == column)?;
                values::format_date(value, oid, spec)
            });
            let text = formatted.map_or(Cow::Borrowed(value), Cow::Owned);
            if let Some(max) = self.max_field_width
                && text.len() > max
                && text.chars().nth(max).is_some()
            {
                let mut shortened: String = text.chars().take(max.saturating_sub(3)).collect();
                shortened.push_str("...");
                return Cow::Owned(shortened);
            }
            text
        })
    }
}

fn table_lines<'a, T>(
    headers: &'a [T],
    rows: &'a [impl AsRef<[T]>],
    include_headers: bool,
) -> impl Iterator<Item = &'a [T]> {
    include_headers
        .then_some(headers)
        .into_iter()
        .chain(rows.iter().map(AsRef::as_ref))
}
