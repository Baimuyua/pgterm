//! Local integration test adapter. The production CLI never invokes this tool.
use pgterm_special::{NamedAction, Output, Settings, execute, named, parse};
use postgres::{Config, NoTls};
use serde_json::{Value, json};
use std::io::{self, BufRead};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut client = Config::new()
        .host("127.0.0.1")
        .port(
            std::env::args()
                .nth(1)
                .ok_or("missing test port")?
                .parse()?,
        )
        .user("postgres")
        .dbname("postgres")
        .connect(NoTls)?;
    let mut settings = Settings::default();
    let queries: Vec<(String, String)> = serde_json::from_str(include_str!("../tests/named.json"))?;
    for line in io::stdin().lock().lines() {
        let line = line?;
        if matches!(line.as_str(), "BEGIN" | "ROLLBACK" | "COMMIT") {
            client.batch_execute(&line)?;
            println!("{}", json!(line));
            continue;
        }
        let cmd = parse(&line).ok_or_else(|| format!("unrecognized command {line}"))?;
        let result = if let Some(status) = settings.apply(&cmd) {
            Ok(Some(vec![Output::message(status)]))
        } else if matches!(cmd.name, r"\n" | r"\np" | r"\ne" | r"\ns" | r"\nd") {
            match named(&cmd, &queries) {
                Ok(NamedAction::Display(out)) => Ok(Some(vec![out])),
                Ok(NamedAction::Run { sql, title }) => {
                    println!("{}", json!({"sql":sql,"title":title}));
                    continue;
                }
                Ok(_) => return Err("probe never writes named queries".into()),
                Err(error) => Err(error),
            }
        } else {
            execute(&mut client, &cmd)
        };
        let output = match result {
            Ok(Some(outputs)) => Value::Array(
                outputs
                    .iter()
                    .map(|o| json!([o.title, o.headers, o.rows, o.status]))
                    .collect(),
            ),
            Ok(None) => return Err(format!("unsupported command {line}").into()),
            Err(error) => json!({"error":error}),
        };
        println!("{output}");
    }
    Ok(())
}
