use super::{Colors, Table, colors::Paint, table_lines};
use std::borrow::Cow;
use unicode_width::UnicodeWidthStr;

type Border = (char, char, char, char);

fn border(widths: &[usize], (left, mid, right, stroke): Border, pad: usize) -> String {
    let cells = widths
        .iter()
        .map(|w| stroke.to_string().repeat(*w + pad * 2))
        .collect::<Vec<_>>();
    format!("{left}{}{right}", cells.join(&mid.to_string()))
}

pub(super) fn aligned(
    headers: &[Cow<'_, str>],
    rows: &[&[Cow<'_, str>]],
    name: &str,
    colors: Option<(&Colors, &Table)>,
) -> String {
    let include_headers = name != "minimal" && !headers.is_empty();
    let count = headers.len().max(rows.first().map_or(0, |row| row.len()));
    let mut widths = vec![0; count];
    for row in table_lines(headers, rows, include_headers) {
        for (i, value) in row.iter().enumerate().take(count) {
            widths[i] = widths[i].max(value.lines().map(UnicodeWidthStr::width).max().unwrap_or(0));
        }
    }
    let ascii = ('+', '+', '+', '-');
    let (top, middle, bottom, between, bar) = match name {
        "plain" | "minimal" | "simple" | "rst" => (None, None, None, None, ' '),
        "pipe" | "orgtbl" | "github" => (
            None,
            Some(('|', if name == "orgtbl" { '+' } else { '|' }, '|', '-')),
            None,
            None,
            '|',
        ),
        "psql_unicode" | "mysql_unicode" => (
            Some(('┌', '┬', '┐', '─')),
            Some(('├', '┼', '┤', '─')),
            Some(('└', '┴', '┘', '─')),
            None,
            '│',
        ),
        "mysql_heavy" => (
            Some(('┏', '┳', '┓', '━')),
            Some(('┣', '╋', '┫', '━')),
            Some(('┗', '┻', '┛', '━')),
            None,
            '┃',
        ),
        "double" => (
            Some(('╔', '╦', '╗', '═')),
            Some(('╠', '╬', '╣', '═')),
            Some(('╚', '╩', '╝', '═')),
            None,
            '║',
        ),
        "fancy_grid" => (
            Some(('╒', '╤', '╕', '═')),
            Some(('╞', '╪', '╡', '═')),
            Some(('╘', '╧', '╛', '═')),
            Some(('├', '┼', '┤', '─')),
            '│',
        ),
        "grid" => (
            Some(ascii),
            Some(('+', '+', '+', '=')),
            Some(ascii),
            Some(ascii),
            '|',
        ),
        "psql" => (
            Some(ascii),
            Some(('|', '+', '|', '-')),
            Some(ascii),
            None,
            '|',
        ),
        _ => (Some(ascii), Some(ascii), Some(ascii), None, '|'),
    };
    let simple_line = |stroke: &str| {
        widths
            .iter()
            .map(|w| stroke.repeat(*w))
            .collect::<Vec<_>>()
            .join("  ")
    };
    let between = between.map(|style| border(&widths, style, 1));
    let spaces = " ".repeat(widths.iter().copied().max().unwrap_or_default());
    let estimated = (widths.iter().sum::<usize>() + count * 3 + 2).saturating_mul(rows.len());
    let mut out = String::with_capacity(estimated.min(16 * 1024 * 1024));
    if name == "rst" {
        line(&mut out, &simple_line("="));
    }
    if let Some(top) = top {
        line(&mut out, &border(&widths, top, 1));
    }
    for (index, row) in table_lines(headers, rows, include_headers).enumerate() {
        let paint = colors.map(|(colors, table)| {
            colors.paint(table, index.checked_sub(usize::from(include_headers)))
        });
        if row.iter().any(|v| v.contains('\n')) {
            let mut parts: Vec<_> = row.iter().map(|cell| cell.split('\n').peekable()).collect();
            while parts.iter_mut().any(|part| part.peek().is_some()) {
                let cells = parts.iter_mut().map(|part| part.next().unwrap_or_default());
                write_row(&mut out, cells, &widths, bar, &spaces, paint);
                // Ragged input may have additional columns outside the display range.
                for part in parts.iter_mut().skip(count) {
                    part.next();
                }
            }
        } else {
            write_row(
                &mut out,
                row.iter().map(AsRef::as_ref),
                &widths,
                bar,
                &spaces,
                paint,
            );
        }
        if include_headers && index == 0 {
            if name == "pipe" {
                let cols: Vec<_> = widths
                    .iter()
                    .map(|w| format!(":{}", "-".repeat(w + 1)))
                    .collect();
                line(&mut out, &format!("|{}|", cols.join("|")));
            } else if let Some(middle) = middle {
                line(&mut out, &border(&widths, middle, 1));
            } else if matches!(name, "simple" | "rst") {
                line(
                    &mut out,
                    &simple_line(if name == "rst" { "=" } else { "-" }),
                );
            }
        } else if let Some(between) = &between
            && index + 1 < rows.len() + usize::from(include_headers)
        {
            line(&mut out, between);
        }
    }
    if let Some(bottom) = bottom {
        line(&mut out, &border(&widths, bottom, 1));
    }
    if name == "rst" {
        line(&mut out, &simple_line("="));
    }
    out.pop();
    out
}

fn line(out: &mut String, text: &str) {
    out.push_str(text);
    out.push('\n');
}

fn write_row<'a>(
    out: &mut String,
    mut cells: impl Iterator<Item = &'a str>,
    widths: &[usize],
    bar: char,
    spaces: &str,
    paint: Option<Paint<'_>>,
) {
    let start = out.len();
    let bare = bar == ' ';
    if !bare {
        out.push(bar);
        out.push(' ');
    }
    for (i, &width) in widths.iter().enumerate() {
        if i > 0 {
            out.push(' ');
            if !bare {
                out.push(bar);
            }
            out.push(' ');
        }
        let cell = cells.next().unwrap_or_default();
        if let Some(paint) = paint {
            paint.cell(out, i, cell);
        } else {
            out.push_str(cell);
        }
        if !bare || i + 1 < widths.len() {
            out.push_str(&spaces[..width.saturating_sub(cell.width())]);
        }
    }
    if bare {
        out.truncate(start + out[start..].trim_end().len());
    } else {
        out.push(' ');
        out.push(bar);
    }
    out.push('\n');
}
