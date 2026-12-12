use super::{Format, Table};
use std::fmt::Write;
use unicode_width::UnicodeWidthStr;

impl Format<'_> {
    pub(super) fn vertical(&self, table: &Table) -> String {
        let width = table.headers.iter().map(|h| h.width()).max().unwrap_or(0);
        let labels: Vec<_> = table
            .headers
            .iter()
            .map(|name| format!("{name}{} | ", " ".repeat(width - name.width())))
            .collect();
        let continuation = format!("{} | ", " ".repeat(width));
        let mut out = String::new();
        for (index, row) in table.rows.iter().enumerate() {
            let _ = writeln!(out, "-[ RECORD {} ]-------------------------", index + 1);
            for (label, cell) in labels.iter().zip(self.cells(table, row)) {
                for (line_no, line) in cell.split('\n').enumerate() {
                    out.push_str(if line_no == 0 { label } else { &continuation });
                    out.push_str(line);
                    out.push('\n');
                }
            }
        }
        out.pop();
        out
    }
}
