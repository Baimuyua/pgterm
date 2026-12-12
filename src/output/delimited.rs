use super::{Format, Table};

impl Format<'_> {
    pub(super) fn delimited(&self, table: &Table) -> String {
        let sep = if self.name.contains("tab") || self.name.starts_with("tsv") {
            '\t'
        } else {
            ','
        };
        let always = self.name == "csv" && !cfg!(windows);
        let mut out = String::new();
        if !self.name.ends_with("noheader") && !table.headers.is_empty() {
            write_row(&mut out, &table.headers, sep, always);
        }
        for row in &table.rows {
            write_row(&mut out, self.cells(table, row), sep, always);
        }
        out.pop();
        out
    }
}

fn write_row(
    out: &mut String,
    fields: impl IntoIterator<Item = impl AsRef<str>>,
    sep: char,
    always: bool,
) {
    for (i, field) in fields.into_iter().enumerate() {
        if i > 0 {
            out.push(sep);
        }
        let field = field.as_ref();
        if always || field.contains([sep, '"', '\n', '\r']) {
            out.push('"');
            let mut rest = field;
            while let Some((part, next)) = rest.split_once('"') {
                out.push_str(part);
                out.push_str("\"\"");
                rest = next;
            }
            out.push_str(rest);
            out.push('"');
        } else {
            out.push_str(field);
        }
    }
    out.push('\n');
}
