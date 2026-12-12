//! Read function or table metadata from JSON lines and print the analyzed fields.
use pgterm_sql_analysis::meta::{ColumnMetadata, FunctionMetadata, FunctionRow, TableMetadata};
use serde::{Deserialize, Serialize};
use std::io::{self, BufRead, Write};

#[derive(Deserialize)]
#[serde(tag = "kind", content = "data")]
enum Input {
    Function(FunctionRow),
    Table { name: String, columns: Vec<String> },
}

#[derive(Serialize)]
struct FunctionObservation {
    metadata: FunctionMetadata,
    args: Vec<ColumnMetadata>,
    fields: Result<Vec<ColumnMetadata>, String>,
    has_variadic: Option<bool>,
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut out = io::BufWriter::new(io::stdout().lock());
    for line in io::stdin().lock().lines() {
        match serde_json::from_str(&line?)? {
            Input::Function(row) => {
                let metadata = FunctionMetadata::from(row);
                let observation = FunctionObservation {
                    args: metadata.args(),
                    fields: metadata.fields().map_err(|e| e.to_string()),
                    has_variadic: metadata.has_variadic(),
                    metadata,
                };
                serde_json::to_writer(&mut out, &observation)?;
            }
            Input::Table { name, columns } => {
                let columns = columns
                    .into_iter()
                    .map(|n| ColumnMetadata::new(n, None))
                    .collect();
                serde_json::to_writer(&mut out, &TableMetadata { name, columns })?;
            }
        }
        writeln!(out)?;
    }
    Ok(())
}
