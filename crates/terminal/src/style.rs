use nu_ansi_term::{Color, Style};
use unicode_width::UnicodeWidthChar;

/// ANSI prefix for a pgclirc color setting. Unstyled output needs no reset.
pub fn ansi_style(spec: &str) -> String {
    let mut style = Style::default();
    apply_style(&mut style, spec);
    style.prefix().to_string()
}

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
    if value.starts_with('#')
        && hex.len() == 3
        && let Ok(color) = u16::from_str_radix(hex, 16)
    {
        let channel = |bits: u16| (bits & 0xf) as u8 * 17;
        return Some(Color::Rgb(
            channel(color >> 8),
            channel(color >> 4),
            channel(color),
        ));
    }
    if hex.len() == 6
        && let Ok(color) = u32::from_str_radix(hex, 16)
    {
        return Some(Color::Rgb(
            (color >> 16) as u8,
            (color >> 8) as u8,
            color as u8,
        ));
    }
    match hex.trim_start_matches("ansi") {
        "default" => Some(Color::Default),
        "black" => Some(Color::Black),
        "red" | "darkred" => Some(Color::Red),
        "green" | "darkgreen" => Some(Color::Green),
        "yellow" | "brown" => Some(Color::Yellow),
        "blue" | "darkblue" => Some(Color::Blue),
        "magenta" | "purple" => Some(Color::Purple),
        "cyan" | "teal" => Some(Color::Cyan),
        "gray" | "lightgray" => Some(Color::White),
        "brightblack" | "darkgray" => Some(Color::DarkGray),
        "brightred" => Some(Color::LightRed),
        "brightgreen" => Some(Color::LightGreen),
        "brightyellow" => Some(Color::LightYellow),
        "brightblue" => Some(Color::LightBlue),
        "brightmagenta" | "fuchsia" => Some(Color::LightPurple),
        "brightcyan" | "turquoise" => Some(Color::LightCyan),
        "white" | "brightwhite" => Some(Color::LightGray),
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_output_styles_without_wrapping_the_text() {
        assert_eq!(ansi_style(""), "");
        assert_eq!(ansi_style("noinherit"), "");
        assert_eq!(ansi_style("bold #00ff5f"), "\x1b[1;38;2;0;255;95m");
        assert_eq!(ansi_style("bg:#848484"), "\x1b[48;2;132;132;132m");
        assert_eq!(ansi_style("fg:#abf"), "\x1b[38;2;170;187;255m");
        assert_eq!(ansi_style("fg:ansibrightred"), "\x1b[91m");
        assert_eq!(ansi_style("bg:#ansiteal"), "\x1b[46m");
    }
}
