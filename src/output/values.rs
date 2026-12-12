use chrono::{
    DateTime, NaiveDate, NaiveDateTime, NaiveTime,
    format::{Item, StrftimeItems},
};

fn group_number(value: &str, separator: char) -> String {
    let negative = value.starts_with(['-', '+']);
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
    if spec.is_empty() {
        return None;
    }
    let (separator, style) = if let Some(style) = spec.strip_prefix(',') {
        (Some(','), style)
    } else if let Some(style) = spec.strip_prefix('_') {
        (Some('_'), style)
    } else {
        (None, spec)
    };
    let result = if style == "d" || style == "g" || style.is_empty() {
        value.to_owned()
    } else if let Some(precision) = style.strip_prefix('.').and_then(|s| s.strip_suffix('f')) {
        let precision = precision.parse::<usize>().ok()?.min(100);
        format!("{:.*}", precision, value.parse::<f64>().ok()?)
    } else {
        let precision = style.strip_prefix('.').and_then(|s| s.strip_suffix('e'))?;
        let precision = precision.parse::<usize>().ok()?.min(100);
        format!("{:.*e}", precision, value.parse::<f64>().ok()?)
    };
    Some(match separator {
        Some(separator) => group_number(&result, separator),
        None => result,
    })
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
