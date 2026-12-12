use super::{Table, arrays};
use std::fmt::Write;

#[derive(Clone, Copy)]
enum Kind {
    Bool,
    Number,
    Array(u32),
    Text,
}

pub(super) fn json_lines(table: &Table, escaped: bool, literal_arrays: bool, null: &str) -> String {
    // Escaping a column label, looking up the type and classifying arrays
    // are all per-column work. Include the punctuation in the cached prefix.
    let columns: Vec<_> = table
        .headers
        .iter()
        .enumerate()
        .map(|(i, name)| {
            let mut prefix = Vec::with_capacity(name.len() + 4);
            if i > 0 {
                prefix.push(b',');
            }
            serde_json::to_writer(&mut prefix, name).expect("strings are serializable");
            prefix.push(b':');
            let oid = table.types.get(i).copied().unwrap_or_default();
            let kind = match oid {
                16 => Kind::Bool,
                20 | 21 | 23 | 26 | 700 | 701 => Kind::Number,
                _ if arrays::supported(oid) => Kind::Array(oid),
                _ => Kind::Text,
            };
            (prefix, kind)
        })
        .collect();
    let estimated: usize = columns.iter().map(|(prefix, _)| prefix.len() + 8).sum();
    let mut out = Vec::with_capacity(
        estimated
            .saturating_mul(table.rows.len())
            .min(16 * 1024 * 1024),
    );
    for row in &table.rows {
        if !out.is_empty() {
            out.push(b'\n');
        }
        out.push(b'{');
        for (i, (prefix, kind)) in columns.iter().enumerate() {
            out.extend_from_slice(prefix);
            match (row.get(i).and_then(Option::as_deref), *kind) {
                (None, _) => out.extend_from_slice(b"null"),
                (Some(text), Kind::Array(ty)) => {
                    let style = if literal_arrays {
                        arrays::Style::Literal(null)
                    } else {
                        arrays::Style::Json
                    };
                    if let Some(data) = arrays::render(text, ty, style) {
                        if literal_arrays {
                            serde_json::to_writer(&mut out, &data).unwrap();
                        } else {
                            out.extend_from_slice(data.as_bytes());
                        }
                    } else {
                        serde_json::to_writer(&mut out, text).unwrap();
                    }
                }
                (Some("True"), Kind::Bool) => out.extend_from_slice(b"true"),
                (Some("False"), Kind::Bool) => out.extend_from_slice(b"false"),
                (Some(text), Kind::Number) if text.parse::<serde_json::Number>().is_ok() => {
                    out.extend_from_slice(text.as_bytes())
                }
                (Some(text), _) => serde_json::to_writer(&mut out, text)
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

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cached_column_types_preserve_missing_cells_and_escaped_keys() {
        let table = Table {
            headers: vec!["中文\"".into(), "a".into(), "flag".into(), "v".into()],
            types: vec![25, 1007, 16, 701],
            rows: vec![
                vec![
                    Some("x".into()),
                    Some("{1,NULL}".into()),
                    Some("True".into()),
                    Some("Infinity".into()),
                ],
                vec![None, None, Some("False".into()), Some("0.5".into())],
                vec![],
            ],
            ..Table::default()
        };
        for plain in [false, true] {
            let text = json_lines(&table, !plain, false, "");
            assert!(plain || text.is_ascii());
            let parsed: Vec<serde_json::Value> = text
                .lines()
                .map(|s| serde_json::from_str(s).unwrap())
                .collect();
            assert_eq!(
                parsed[0],
                serde_json::json!({"中文\"":"x","a":[1,null],"flag":true,"v":"Infinity"})
            );
            assert_eq!(parsed[1]["v"], 0.5);
            assert_eq!(parsed[1]["flag"], false);
            assert!(
                parsed[2]
                    .as_object()
                    .unwrap()
                    .values()
                    .all(serde_json::Value::is_null)
            );
        }
    }
}
