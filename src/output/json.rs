use super::Table;
use std::fmt::Write;

pub(super) fn json_lines(table: &Table, escaped: bool) -> String {
    let keys: Vec<_> = table
        .headers
        .iter()
        .map(|name| serde_json::to_vec(name).expect("strings are serializable"))
        .collect();
    let mut out = Vec::new();
    for row in &table.rows {
        if !out.is_empty() {
            out.push(b'\n');
        }
        out.push(b'{');
        for (i, key) in keys.iter().enumerate() {
            if i > 0 {
                out.push(b',');
            }
            out.extend_from_slice(key);
            out.push(b':');
            let ty = table.types.get(i).copied().unwrap_or_default();
            match row.get(i).and_then(Option::as_deref) {
                None => out.extend_from_slice(b"null"),
                Some("True") if ty == 16 => out.extend_from_slice(b"true"),
                Some("False") if ty == 16 => out.extend_from_slice(b"false"),
                Some(text)
                    if matches!(ty, 20 | 21 | 23 | 26 | 700 | 701)
                        && text.parse::<serde_json::Number>().is_ok() =>
                {
                    out.extend_from_slice(text.as_bytes())
                }
                Some(text) => serde_json::to_writer(&mut out, text)
                    .expect("writing a string to a Vec cannot fail"),
            }
        }
        out.push(b'}');
    }
    let json = String::from_utf8(out).expect("JSON is UTF-8");
    if !escaped || json.is_ascii() {
        return json;
    }
    let mut ascii = String::with_capacity(json.len());
    for c in json.chars() {
        if c.is_ascii() {
            ascii.push(c);
        } else {
            for code in c.encode_utf16(&mut [0; 2]) {
                let _ = write!(ascii, "\\u{code:04x}");
            }
        }
    }
    ascii
}
