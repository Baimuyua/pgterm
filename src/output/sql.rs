use super::Table;

fn sql_text(value: Option<&str>, ty: u32) -> String {
    match value {
        None => "NULL".into(),
        Some(v) if ty == 17 && v.starts_with("\\x") => format!("X'{}'", &v[2..]),
        Some(v) => format!("'{}'", v.replace('\'', "''")),
    }
}

fn sql_identifier(s: &str) -> String {
    format!("\"{}\"", s.replace('"', "\"\""))
}

pub(super) fn sql_statements(table: &Table, name: &str, sql: &str) -> String {
    let name_of_table = pgterm_sql_analysis::tables::extract_tables(sql)
        .into_iter()
        .next()
        .map_or_else(
            || sql_identifier("DUAL"),
            |r| {
                let name = sql_identifier(&r.name);
                r.schema.map_or_else(
                    || name.clone(),
                    |schema| format!("{}.{}", sql_identifier(&schema), name),
                )
            },
        );
    let headers: Vec<_> = table.headers.iter().map(|s| sql_identifier(s)).collect();
    let mut lines = Vec::new();
    let literal = |row: &[Option<String>], i: usize| {
        sql_text(
            row.get(i).and_then(Option::as_deref),
            table.types.get(i).copied().unwrap_or_default(),
        )
    };
    if name == "sql-insert" {
        lines.push(format!(
            "INSERT INTO {name_of_table} ({}) VALUES",
            headers.join(", ")
        ));
        for (i, row) in table.rows.iter().enumerate() {
            let values: Vec<_> = (0..row.len()).map(|i| literal(row, i)).collect();
            lines.push(format!(
                "{}({})",
                if i == 0 { "  " } else { ", " },
                values.join(", ")
            ));
        }
        lines.push(";".into());
    } else {
        let keys = if name.ends_with("-2") { 2 } else { 1 };
        if keys > headers.len() {
            return String::new();
        }
        for row in &table.rows {
            lines.push(format!("UPDATE {name_of_table} SET"));
            for (i, header) in headers.iter().enumerate().skip(keys) {
                lines.push(format!(
                    "{}{header} = {}",
                    if i == keys { "  " } else { ", " },
                    literal(row, i)
                ));
            }
            let filter: Vec<_> = headers
                .iter()
                .take(keys)
                .enumerate()
                .map(|(i, name)| format!("{name} = {}", literal(row, i)))
                .collect();
            lines.push(format!("WHERE {};", filter.join(" AND ")));
        }
    }
    lines.join("\n")
}
