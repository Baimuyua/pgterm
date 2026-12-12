use super::table_lines;
use std::borrow::Cow;

fn html(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#x27;")
}

fn latex(value: &str) -> String {
    value
        .chars()
        .map(|c| match c {
            '\\' => r"\textbackslash{}".into(),
            '&' | '%' | '$' | '#' | '_' | '{' | '}' => format!("\\{c}"),
            '~' => r"\textasciitilde{}".into(),
            '^' => r"\textasciicircum{}".into(),
            '<' => r"\ensuremath{<}".into(),
            '>' => r"\ensuremath{>}".into(),
            c => c.to_string(),
        })
        .collect()
}

pub(super) fn markup(headers: &[Cow<'_, str>], rows: &[Vec<Cow<'_, str>>], name: &str) -> String {
    let include_headers = !headers.is_empty();
    let mut lines = Vec::new();
    match name {
        "html" => {
            lines.push("<table>".into());
            if include_headers {
                lines.push("<thead>".into());
                lines.push(format!(
                    "<tr>{}</tr>",
                    headers
                        .iter()
                        .map(|v| format!("<th>{}</th>", html(v)))
                        .collect::<String>()
                ));
                lines.push("</thead>".into());
            }
            lines.push("<tbody>".into());
            for row in rows {
                lines.push(format!(
                    "<tr>{}</tr>",
                    row.iter()
                        .map(|v| format!("<td>{}</td>", html(v)))
                        .collect::<String>()
                ));
            }
            lines.extend(["</tbody>".into(), "</table>".into()]);
        }
        "latex" | "latex_booktabs" => {
            let books = name == "latex_booktabs";
            lines.push(format!(
                "\\begin{{tabular}}{{{}}}",
                "l".repeat(headers.len())
            ));
            lines.push(if books { r"\toprule" } else { r"\hline" }.into());
            for (i, row) in table_lines(headers, rows, include_headers).enumerate() {
                lines.push(format!(
                    " {} \\\\",
                    row.iter().map(|v| latex(v)).collect::<Vec<_>>().join(" & ")
                ));
                if i == 0 && include_headers {
                    lines.push(if books { r"\midrule" } else { r"\hline" }.into());
                }
            }
            lines.push(if books { r"\bottomrule" } else { r"\hline" }.into());
            lines.push(r"\end{tabular}".into());
        }
        "mediawiki" => {
            lines.extend([
                "{| class=\"wikitable\" style=\"text-align: left;\"".into(),
                "|+ <!-- caption -->".into(),
            ]);
            for (i, row) in table_lines(headers, rows, include_headers).enumerate() {
                lines.push("|-".into());
                if i == 0 && include_headers {
                    lines.push(format!("! {}", row.join(" !! ")));
                } else {
                    lines.push(format!("| {}", row.join(" || ")));
                }
            }
            lines.push("|}".into());
        }
        _ => {
            for (i, row) in table_lines(headers, rows, include_headers).enumerate() {
                let head = i == 0 && include_headers;
                lines.push(match (name, head) {
                    ("jira", true) => format!("|| {} ||", row.join(" || ")),
                    ("moinmoin", true) => format!("|| ''' {} ''' ||", row.join(" ''' || ''' ")),
                    ("moinmoin", false) => format!("||  {}  ||", row.join("  ||  ")),
                    ("textile", true) => format!("|_.  {} |", row.join(" |_. ")),
                    ("textile", false) if !row.is_empty() => {
                        let mut line = format!("| {}  |", row[0]);
                        for cell in &row[1..] {
                            line.push(' ');
                            line.push_str(cell);
                            line.push_str(" |");
                        }
                        line
                    }
                    _ => format!("| {} |", row.join(" | ")),
                });
            }
        }
    }
    lines.join("\n")
}
