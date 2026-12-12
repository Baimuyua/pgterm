//! Render PostgreSQL's JSON plan as a tree in the interactive terminal.
mod details;
use crate::output::Table;
use details::{Metrics, children};
use serde_json::Value;
use std::fmt::Write;

pub fn render(table: &Table) -> Option<String> {
    let data = table.rows.first()?.first()?.as_deref()?;
    let plans: Vec<Value> = serde_json::from_str(data).ok()?;
    let mut output = String::new();
    for explain in plans {
        let root = explain.get("Plan")?;
        let planning = number(&explain, "Planning Time");
        let execution = number(&explain, "Execution Time");
        let cost = number(root, "Total Cost");
        let _ = writeln!(output, "○ Total Cost: {cost:.2}");
        let _ = writeln!(output, "○ Planning Time: {}", duration(planning));
        let _ = writeln!(output, "○ Execution Time: {}", duration(execution));
        let _ = writeln!(output, "┬");
        node(
            root,
            "",
            true,
            execution,
            cost,
            Metrics::maxima(root),
            &mut output,
        );
    }
    if !table.status.is_empty() {
        output.push_str(&table.status);
    }
    Some(output.trim_end().into())
}

fn number(value: &Value, key: &str) -> f64 {
    value.get(key).and_then(Value::as_f64).unwrap_or_default()
}

fn duration(ms: f64) -> String {
    if ms < 1.0 {
        "<1 ms".into()
    } else if ms < 1000.0 {
        format!("{ms:.2} ms")
    } else if ms < 60_000.0 {
        format!("{:.2} s", ms / 1000.0)
    } else {
        format!("{:.2} m", ms / 60_000.0)
    }
}

fn share(value: f64, total: f64) -> f64 {
    if total > 0.0 {
        value * 100.0 / total
    } else {
        0.0
    }
}

fn node(
    value: &Value,
    prefix: &str,
    last: bool,
    duration_total: f64,
    cost_total: f64,
    max: Metrics,
    out: &mut String,
) {
    let children = children(value);
    let stats = Metrics::of(value);
    let (own_ms, cost) = (stats.ms, stats.cost);
    let label = value
        .get("Node Type")
        .and_then(Value::as_str)
        .unwrap_or("Plan");
    let _ = write!(
        out,
        "{prefix}│\n{prefix}{}─⌠ {label}",
        if last { "└" } else { "├" }
    );
    let prefix = format!("{prefix}{}", if last { "  " } else { "│ " });
    stats.annotate(max, value, label, &prefix, out);
    let _ = writeln!(
        out,
        "{prefix}│ ○ Duration: {} ({:.0}%)",
        duration(own_ms),
        share(own_ms, duration_total)
    );
    let _ = writeln!(
        out,
        "{prefix}│ ○ Cost: {cost:.2} ({:.0}%)",
        share(cost, cost_total)
    );
    let _ = writeln!(out, "{prefix}│ ○ Rows: {:.0}", number(value, "Actual Rows"));
    if let Some(relation) = value.get("Relation Name").and_then(Value::as_str) {
        let schema = value
            .get("Schema")
            .and_then(Value::as_str)
            .unwrap_or("unknown");
        let _ = writeln!(out, "{prefix}│   on {schema}.{relation}");
    }
    for (label, key) in [
        ("using", "Index Name"),
        ("condition", "Index Cond"),
        ("on", "Hash Cond"),
        ("join", "Join Type"),
        ("join filter", "Join Filter"),
        ("merge", "Merge Cond"),
        ("filter", "Filter"),
        ("CTE", "CTE Name"),
    ] {
        if let Some(detail) = value.get(key).and_then(Value::as_str) {
            let _ = writeln!(out, "{prefix}│   {label} {detail}");
        }
    }
    for (i, child) in children.iter().enumerate() {
        node(
            child,
            &prefix,
            i + 1 == children.len(),
            duration_total,
            cost_total,
            max,
            out,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn explains_outliers_estimates_predicates_and_outputs() {
        let json = r#"[{"Plan":{"Node Type":"Limit","Actual Total Time":12,"Total Cost":25,"Actual Rows":1,"Actual Loops":1,"Plans":[
            {"Node Type":"Seq Scan","Actual Total Time":10,"Actual Loops":1,"Total Cost":20,"Plan Rows":1,"Actual Rows":250,"Filter":"(x > 1)","Rows Removed by Filter":13,"Output":["x","y"]}
        ]},"Execution Time":12}]"#;
        let plan = render(&Table {
            rows: vec![vec![Some(json.into())]],
            ..Default::default()
        })
        .unwrap();
        for text in [
            "Seq Scan",
            "slowest",
            "costliest",
            "largest",
            "bad estimate",
            "Underestimated",
            "250x",
            "13 rows",
            "x + y",
            "Scans",
        ] {
            assert!(plan.contains(text), "{text} missing from {plan}");
        }
    }
}
