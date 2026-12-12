//! Match Click's default non-interactive layout, including its two-column wrapping.
use crate::options::{Kind, OPTIONS};
use std::fmt::Write;

pub fn render() -> String {
    let entries: Vec<_> = OPTIONS
        .iter()
        .map(|&(name, short, kind, description)| {
            let mut label = short.map_or_else(String::new, |c| format!("-{c}, "));
            label.push_str("--");
            label.push_str(name);
            label.push_str(match kind {
                Kind::Flag => "",
                Kind::Integer => " INTEGER",
                Kind::File => " FILE",
                Kind::Text => " TEXT",
            });
            (label, description)
        })
        .collect();
    let width = entries
        .iter()
        .map(|(label, _)| label.len())
        .max()
        .unwrap_or_default();
    let mut output = format!(
        "Usage: {} [OPTIONS] [DBNAME] [USERNAME]\n\nOptions:\n",
        crate::cli::ROOT
    );
    let indent = " ".repeat(width + 4);
    for (label, description) in entries {
        let _ = write!(output, "  {label:width$}  ");
        let mut col = indent.len();
        for word in description.split_whitespace() {
            if col > indent.len() {
                if col + 1 + word.len() > 78 {
                    output.push('\n');
                    output.push_str(&indent);
                    col = indent.len();
                } else {
                    output.push(' ');
                    col += 1;
                }
            }
            output.push_str(word);
            col += word.len();
        }
        output.push('\n');
    }
    output
}
