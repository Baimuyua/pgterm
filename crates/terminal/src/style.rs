use nu_ansi_term::{Color, Style};
use unicode_width::UnicodeWidthChar;

pub(crate) fn configured_style(overrides: &[(String, String)], name: &str, default: &str) -> Style {
    let mut style = Style::default();
    apply_style(&mut style, default);
    if let Some((_, spec)) = overrides.iter().find(|(key, _)| key == name) {
        apply_style(&mut style, spec);
    }
    style
}

pub(crate) fn apply_style(style: &mut Style, spec: &str) {
    for item in spec.split_whitespace() {
        match item {
            "bold" => style.is_bold = true,
            "nobold" => style.is_bold = false,
            "italic" => style.is_italic = true,
            "noitalic" => style.is_italic = false,
            "underline" => style.is_underline = true,
            "nounderline" => style.is_underline = false,
            "reverse" => style.is_reverse = true,
            "noreverse" => style.is_reverse = false,
            "noinherit" => *style = Style::default(),
            color if color.starts_with("bg:") => style.background = parse_color(&color[3..]),
            color => {
                if let Some(color) = parse_color(color.strip_prefix("fg:").unwrap_or(color)) {
                    style.foreground = Some(color);
                }
            }
        }
    }
}

pub(crate) fn parse_color(value: &str) -> Option<Color> {
    let hex = value.trim_start_matches('#');
    if hex.len() == 6
        && let Ok(color) = u32::from_str_radix(hex, 16)
    {
        return Some(Color::Rgb(
            (color >> 16) as u8,
            (color >> 8) as u8,
            color as u8,
        ));
    }
    match value.trim_start_matches("ansi") {
        "black" => Some(Color::Black),
        "red" => Some(Color::Red),
        "green" => Some(Color::Green),
        "yellow" => Some(Color::Yellow),
        "blue" => Some(Color::Blue),
        "magenta" => Some(Color::Purple),
        "cyan" => Some(Color::Cyan),
        "white" => Some(Color::White),
        "gray" => Some(Color::LightGray),
        "brightblack" => Some(Color::DarkGray),
        "brightwhite" => Some(Color::White),
        _ => None,
    }
}

/// Writes at most `width` terminal cells. Catalog names can contain controls,
/// so the popup displays them as spaces while completing their original text.
pub(crate) fn write_cell(
    output: &mut String,
    text: &str,
    width: usize,
    style: Style,
    color: bool,
    pad: bool,
) -> usize {
    let mut cell = String::new();
    let mut used = 0;
    for ch in text.chars() {
        let ch = if ch.is_control() { ' ' } else { ch };
        let columns = ch.width().unwrap_or_default();
        if used + columns > width {
            break;
        }
        cell.push(ch);
        used += columns;
    }
    if pad {
        cell.push_str(&" ".repeat(width - used));
        used = width;
    }
    if color && !cell.is_empty() {
        output.push_str(&style.paint(cell).to_string());
    } else {
        output.push_str(&cell);
    }
    used
}
