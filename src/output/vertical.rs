use super::{Format, Table};
use std::fmt::Write;
use unicode_width::UnicodeWidthStr;

impl Format<'_> {
    pub(super) fn vertical(&self, table: &Table, colors: Option<&super::Colors>) -> String {
        let width = table.headers.iter().map(|h| h.width()).max().unwrap_or(0);
        let labels: Vec<_> = table
            .headers
            .iter()
            .map(|name| format!("{name}{} | ", " ".repeat(width - name.width())))
            .collect();
        let continuation = format!("{} | ", " ".repeat(width));
        let per_record = 44 + labels.iter().map(|label| label.len() + 8).sum::<usize>();
        let mut out = String::with_capacity(
            per_record
                .saturating_mul(table.rows.len())
                .min(16 * 1024 * 1024),
        );
        for (index, row) in table.rows.iter().enumerate() {
            let _ = writeln!(out, "-[ RECORD {} ]-------------------------", index + 1);
            for (i, (label, cell)) in labels.iter().zip(self.cells(table, row)).enumerate() {
                if colors.is_none() && !cell.contains('\n') {
                    out.push_str(label);
                    out.push_str(&cell);
                    out.push('\n');
                    continue;
                }
                for (line_no, line) in cell.split('\n').enumerate() {
                    let name = if line_no == 0 { label } else { &continuation };
                    if let Some(colors) = colors {
                        colors.paint(table, None).cell(&mut out, i, name);
                        colors.paint(table, Some(index)).cell(&mut out, i, line);
                    } else {
                        out.push_str(name);
                        out.push_str(line);
                    }
                    out.push('\n');
                }
            }
        }
        out.pop();
        out
    }
}
