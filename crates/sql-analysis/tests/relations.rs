//! Compare plain data at the Python TokenList/generator boundary.
use pgterm_sql_analysis::{ctes, tables};
use serde_json::{Value, json};

fn replay(kind: &str, args: &[String]) -> Result<Value, String> {
    let sql = &args[0];
    Ok(match kind {
        "tables" => Value::Array(
            tables::extract_tables(sql)
                .iter()
                .map(|t| {
                    let mut value = json!(t);
                    value["reference"] = json!(t.reference());
                    value
                })
                .collect(),
        ),
        "columns" => json!(ctes::extract_column_names(sql)?),
        "ctes" => json!(ctes::extract_ctes(sql)?),
        "isolate" => {
            let scope = ctes::isolate_query_ctes(sql, &args[1])?;
            let tables = scope
                .local_tables
                .iter()
                .map(|table| {
                    let columns: Vec<_> = table.columns.iter().map(|c| &c.name).collect();
                    json!({"name": table.name, "columns": columns})
                })
                .collect::<Vec<_>>();
            json!({"full_text": scope.full_text, "text_before_cursor": scope.text_before_cursor,
                  "local_tables": tables})
        }
        _ => panic!("unknown case {kind}"),
    })
}

#[test]
fn replay_pgcli_relations() {
    let mut mismatches = Vec::new();
    let mut count = 0;
    for (line, case) in include_str!("relations.jsonl").lines().enumerate() {
        let (kind, args, expected): (String, Vec<String>, Value) =
            serde_json::from_str(case).unwrap();
        let actual = replay(&kind, &args).unwrap_or_else(|error| json!({"error": error}));
        if actual != expected {
            mismatches.push(format!(
                "line {}: {kind} {args:?} expected {expected}, got {actual}",
                line + 1
            ));
        }
        count += 1;
    }
    assert!(count >= 1372);
    assert!(
        mismatches.is_empty(),
        "{} mismatches of {count}\n{}",
        mismatches.len(),
        mismatches.join("\n")
    );
}

#[test]
fn editing_second_cte_uses_character_offsets_and_only_earlier_metadata() {
    let sql = "WITH 名 AS (SELECT 1 AS 列), next_t AS (SELECT * FROM 名)";
    let scope = ctes::isolate_query_ctes(sql, sql.trim_end_matches(')')).unwrap();
    assert!(scope.cursor_in_cte);
    assert_eq!(scope.full_text, "(SELECT * FROM 名)");
    assert_eq!(scope.text_before_cursor, "(SELECT * FROM 名");
    assert_eq!(scope.local_tables.len(), 1);
    assert_eq!(scope.local_tables[0].name, "名");
    assert_eq!(scope.local_tables[0].columns[0].name, "列");
    let done = ctes::isolate_query_ctes(sql, sql).unwrap();
    assert!(!done.cursor_in_cte);
    assert_eq!(done.local_tables.len(), 2);
    assert!(done.full_text.is_empty());
}
