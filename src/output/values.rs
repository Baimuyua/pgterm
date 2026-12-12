use chrono::{
    DateTime, NaiveDate, NaiveDateTime, NaiveTime,
    format::{Item, StrftimeItems},
};

fn group_number(value: &str, separator: char) -> String {
    let negative = value.starts_with(['-', '+', ' ']);
    let (digits, fraction) = value[usize::from(negative)..].split_once('.').map_or(
        (&value[usize::from(negative)..], None),
        |(digits, fraction)| (digits, Some(fraction)),
    );
    if !digits.bytes().all(|b| b.is_ascii_digit()) {
        return value.to_owned();
    }
    let mut output = value[..usize::from(negative)].to_owned();
    for (i, digit) in digits.char_indices() {
        if i != 0 && (digits.len() - i) % 3 == 0 {
            output.push(separator);
        }
        output.push(digit);
    }
    if let Some(fraction) = fraction {
        output.push('.');
        output.push_str(fraction);
    }
    output
}

pub fn format_number(value: &str, spec: &str) -> Option<String> {
    if spec.is_empty() || !spec.is_ascii() {
        return None;
    }
    let mut rest = spec;
    let mut fill = ' ';
    let mut align = '>';
    if let Some(a) = rest
        .chars()
        .nth(1)
        .filter(|a| matches!(a, '<' | '>' | '^' | '='))
    {
        fill = rest.chars().next()?;
        align = a;
        rest = &rest[2..];
    } else if let Some(a) = rest
        .chars()
        .next()
        .filter(|a| matches!(a, '<' | '>' | '^' | '='))
    {
        align = a;
        rest = &rest[1..];
    }
    let sign = rest.chars().next().filter(|v| matches!(v, '+' | '-' | ' '));
    if sign.is_some() {
        rest = &rest[1..];
    }
    if rest.starts_with('0') && fill == ' ' {
        fill = '0';
        align = '=';
    }
    let width_str = rest.split_at(rest.bytes().take_while(u8::is_ascii_digit).count());
    let width = if width_str.0.is_empty() {
        0
    } else {
        width_str.0.parse::<usize>().ok()?.min(4096)
    };
    rest = width_str.1;
    let separator = rest.chars().next().filter(|s| matches!(s, ',' | '_'));
    if separator.is_some() {
        rest = &rest[1..];
    }
    let precision = if let Some(after) = rest.strip_prefix('.') {
        let (n, style) = after.split_at(after.bytes().take_while(u8::is_ascii_digit).count());
        rest = style;
        Some(n.parse::<usize>().ok()?.min(100))
    } else {
        None
    };
    let digits = precision.unwrap_or(6);
    let mut result = match rest {
        "" | "d" | "n" => value.to_owned(),
        "f" | "F" => format!("{:.*}", digits, value.parse::<f64>().ok()?),
        "%" => format!("{:.*}%", digits, value.parse::<f64>().ok()? * 100.0),
        "e" | "E" => exponential(value.parse().ok()?, digits, rest, false),
        "g" | "G" if precision.is_none() => value.to_owned(),
        "g" | "G" => {
            let x = value.parse::<f64>().ok()?;
            if x == 0.0 || !x.is_finite() {
                x.to_string()
            } else {
                let power = x.abs().log10().floor() as i32;
                let n = digits.max(1) as i32;
                if power < -4 || power >= n {
                    exponential(
                        x,
                        (n - 1) as usize,
                        if rest == "G" { "E" } else { "e" },
                        true,
                    )
                } else {
                    trim_fraction(&format!("{:.*}", (n - 1 - power) as usize, x)).into()
                }
            }
        }
        "x" | "X" | "b" | "o" => {
            let x = value.parse::<i128>().ok()?;
            let abs = x.unsigned_abs();
            let mut v = match rest {
                "x" => format!("{abs:x}"),
                "X" => format!("{abs:X}"),
                "b" => format!("{abs:b}"),
                _ => format!("{abs:o}"),
            };
            if x < 0 {
                v.insert(0, '-');
            }
            v
        }
        _ => return None,
    };
    if !result.starts_with('-')
        && let Some(s @ ('+' | ' ')) = sign
    {
        result.insert(0, s);
    }
    if let Some(separator) = separator {
        let end = result.find(['e', 'E', '%']).unwrap_or(result.len());
        let mut grouped = group_number(&result[..end], separator);
        grouped.push_str(&result[end..]);
        result = grouped;
    }
    let pad = width.saturating_sub(result.len());
    if pad > 0 {
        let left = match align {
            '<' => 0,
            '^' => pad / 2,
            _ => pad,
        };
        let start = usize::from(align == '=' && result.starts_with(['+', '-', ' ']));
        result.insert_str(start, &fill.to_string().repeat(left));
        result.extend(std::iter::repeat_n(fill, pad - left));
    }
    Some(result)
}
fn trim_fraction(x: &str) -> &str {
    if x.contains('.') {
        x.trim_end_matches('0').trim_end_matches('.')
    } else {
        x
    }
}
fn exponential(x: f64, digits: usize, marker: &str, trim: bool) -> String {
    let formatted = format!("{x:.digits$e}");
    if let Some((mantissa, exponent)) = formatted.split_once('e')
        && let Ok(power) = exponent.parse::<i32>()
    {
        let m = if trim {
            trim_fraction(mantissa)
        } else {
            mantissa
        };
        format!("{m}{marker}{power:+03}")
    } else {
        formatted
    }
}

pub fn format_date(value: &str, oid: u32, spec: &str) -> Option<String> {
    let directives: Vec<_> = StrftimeItems::new(spec).collect();
    if directives.contains(&Item::Error) {
        return None;
    }
    use std::fmt::Write;
    let mut output = String::new();
    let directives = directives.iter();
    let result = match oid {
        1082 => write!(
            output,
            "{}",
            NaiveDate::parse_from_str(value, "%Y-%m-%d")
                .ok()?
                .format_with_items(directives)
        ),
        1083 => write!(
            output,
            "{}",
            NaiveTime::parse_from_str(value, "%H:%M:%S%.f")
                .ok()?
                .format_with_items(directives)
        ),
        1114 => write!(
            output,
            "{}",
            NaiveDateTime::parse_from_str(value, "%Y-%m-%d %H:%M:%S%.f")
                .ok()?
                .format_with_items(directives)
        ),
        1184 => write!(
            output,
            "{}",
            DateTime::parse_from_str(value, "%Y-%m-%d %H:%M:%S%.f%#z")
                .ok()?
                .format_with_items(directives)
        ),
        _ => return None,
    };
    result.ok().map(|()| output)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_documented_numeric_and_date_examples() {
        assert_eq!(format_number("-42", "08d").as_deref(), Some("-0000042"));
        assert_eq!(format_number("42.035", ".1%").as_deref(), Some("4203.5%"));
        assert_eq!(
            format_number("123456.78", "+.2e").as_deref(),
            Some("+1.23e+05")
        );
        assert_eq!(
            format_number("-12345678", ",d").as_deref(),
            Some("-12,345,678")
        );
        assert_eq!(
            format_number("123456.78", ",g").as_deref(),
            Some("123,456.78")
        );
        assert_eq!(
            format_date("2025-01-02 23:12:03+08", 1184, "%Y/%m/%d").as_deref(),
            Some("2025/01/02")
        );
    }
}
