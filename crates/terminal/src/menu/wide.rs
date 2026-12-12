use super::{CompletionMenu, label, metadata, write_cell};

/// Candidates run top to bottom, in the same order Tab visits them. A
/// separate line shows the selected item's description, so long descriptions
/// do not crowd out the other columns.
pub(super) struct WideLayout {
    pub(super) cell: usize,
    columns: usize,
    pub(super) rows: u16,
    meta: bool,
}

impl WideLayout {
    pub(super) fn new(menu: &CompletionMenu, width: usize, room: u16) -> Option<Self> {
        if room == 0 || width < 5 || menu.values.is_empty() {
            return None;
        }
        let meta = menu.widest_meta > 0 && room > 1;
        let available = width - 2; // horizontal scroll indicators
        let cell = (menu.widest_label + 2).min(30).min(available);
        let columns = (available / cell).min(menu.values.len().div_ceil(3));
        let rows = menu
            .values
            .len()
            .div_ceil(columns)
            .min(usize::from(room - u16::from(meta)));
        Some(Self {
            cell,
            columns: columns.min(menu.values.len().div_ceil(rows)),
            rows: rows as u16,
            meta,
        })
    }

    pub(super) fn height(&self) -> u16 {
        self.rows + u16::from(self.meta)
    }

    pub(super) fn width(&self) -> usize {
        self.columns * self.cell + 2
    }

    pub(super) fn render(&self, menu: &CompletionMenu, available: u16, color: bool) -> String {
        if available == 0 {
            return String::new();
        }
        let meta = self.meta && available > 1;
        let rows = usize::from(self.rows.min(available - u16::from(meta)));
        let column = menu.selected.unwrap_or(0) / rows;
        let first = (column + 1).saturating_sub(self.columns);
        let next = first + self.columns;
        let total = menu.values.len().div_ceil(rows);
        let padding = " ".repeat(menu.left);
        let mut out = String::new();
        for row in 0..rows {
            if row > 0 {
                out.push_str("\r\n");
            }
            out.push_str(&padding);
            let middle = row == rows / 2;
            out.push(if middle && first > 0 { '<' } else { ' ' });
            for col in first..next {
                let index = col * rows + row;
                let style = if Some(index) == menu.selected {
                    menu.label_selected
                } else {
                    menu.label
                };
                let name = menu.values.get(index).map(label).unwrap_or_default();
                write_cell(&mut out, &format!(" {name}"), self.cell, style, color, true);
            }
            out.push(if middle && next < total { '>' } else { ' ' });
        }
        if meta && let Some(item) = menu.selected.and_then(|index| menu.values.get(index)) {
            out.push_str("\r\n");
            out.push_str(&padding);
            let text = format!(" {}", metadata(item));
            write_cell(&mut out, &text, self.width(), menu.wide_meta, color, true);
        }
        out
    }
}
