use super::Table;
#[derive(Default)]
pub struct Colors {
    pub header: String,
    pub odd: String,
    pub even: String,
    pub null: String,
}
#[derive(Clone, Copy, Default)]
pub(super) struct Paint<'a> {
    regular: &'a str,
    null: &'a str,
    row: &'a [Option<String>],
}
impl Colors {
    pub(super) fn paint<'a>(&'a self, table: &'a Table, index: Option<usize>) -> Paint<'a> {
        if let Some(index) = index {
            Paint {
                regular: if index % 2 == 0 {
                    &self.odd
                } else {
                    &self.even
                },
                null: &self.null,
                row: table.rows.get(index).map_or(&[], Vec::as_slice),
            }
        } else {
            Paint {
                regular: &self.header,
                ..Default::default()
            }
        }
    }
}
impl Paint<'_> {
    pub(super) fn cell(self, out: &mut String, i: usize, text: &str) {
        let color = if !self.null.is_empty() && self.row.get(i).is_some_and(Option::is_none) {
            self.null
        } else {
            self.regular
        };
        out.push_str(color);
        out.push_str(text);
        if !color.is_empty() {
            out.push_str("\x1b[0m");
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::output::Format;
    #[test]
    fn colors_respect_types_and_never_change_exported_data() {
        let fmt = Format {
            name: "psql",
            null: "NULL",
            tuples: false,
            expanded: false,
            terminal_width: None,
            max_field_width: None,
            integer_format: "",
            float_format: "",
            date_formats: &[],
        };
        let c = Colors {
            header: "\x1b[31m".into(),
            odd: "\x1b[32m".into(),
            even: "\x1b[33m".into(),
            null: "\x1b[34m".into(),
        };
        let table = Table {
            headers: vec!["n".into()],
            rows: vec![
                vec![None],
                vec![Some("NULL".into())],
                vec![Some("3".into())],
            ],
            ..Default::default()
        };
        let output = fmt.render_styled(&table, "", Some(&c));
        for text in ["\x1b[31mn", "\x1b[32m3", "\x1b[33mNULL", "\x1b[34mNULL"] {
            assert!(output.contains(text), "{output}");
        }
        assert!(!fmt.render(&table, "").contains('\x1b'));
        let csv = Format { name: "csv", ..fmt };
        assert!(!csv.render_styled(&table, "", Some(&c)).contains('\x1b'));
    }
}
