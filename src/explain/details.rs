use super::number;
use serde_json::Value;
use std::fmt::Write;

pub(super) fn children(v: &Value) -> &[Value] {
    v.get("Plans")
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

#[derive(Default, Clone, Copy)]
pub(super) struct Metrics {
    pub ms: f64,
    pub cost: f64,
    rows: f64,
}

impl Metrics {
    pub fn of(v: &Value) -> Self {
        let mut ms = number(v, "Actual Total Time");
        let mut cost = number(v, "Total Cost");
        for child in children(v) {
            if !matches!(child["Node Type"].as_str(), Some("CTE Scan" | "CTEScan")) {
                ms -= number(child, "Actual Total Time");
                cost -= number(child, "Total Cost");
            }
        }
        Self {
            ms: ms.max(0.0) * number(v, "Actual Loops"),
            cost: cost.max(0.0),
            rows: number(v, "Actual Rows"),
        }
    }
    pub fn maxima(v: &Value) -> Self {
        let mut max = Self::of(v);
        for child in children(v) {
            let c = Self::maxima(child);
            max.ms = max.ms.max(c.ms);
            max.cost = max.cost.max(c.cost);
            max.rows = max.rows.max(c.rows);
        }
        max
    }
    pub fn annotate(self, max: Self, v: &Value, label: &str, prefix: &str, out: &mut String) {
        let planned = number(v, "Plan Rows");
        let min = planned.min(self.rows);
        let factor = if min > 0.0 {
            planned.max(self.rows) / min
        } else {
            0.0
        };
        for (show, name) in [
            (self.ms == max.ms && max.ms > 0.0, "slowest"),
            (self.cost == max.cost && max.cost > 0.0, "costliest"),
            (self.rows == max.rows && max.rows > 0.0, "largest"),
            (factor >= 100.0, "bad estimate"),
        ] {
            if show {
                let _ = write!(out, " [{name}]");
            }
        }
        out.push('\n');
        if let Some(text) = description(label) {
            let _ = writeln!(out, "{prefix}│   {text}");
        }
        if factor >= 10.0 {
            let direction = if planned < self.rows {
                "Underestimated"
            } else {
                "Overestimated"
            };
            let _ = writeln!(
                out,
                "{prefix}│   {direction} by {factor:.0}x (planned {planned:.0} rows)"
            );
        }
        for (key, name) in [
            ("Rows Removed by Filter", "filter"),
            ("Rows Removed by Join Filter", "join filter"),
            ("Rows Removed by Index Recheck", "index recheck"),
        ] {
            if let Some(n) = v.get(key).and_then(Value::as_u64) {
                let _ = writeln!(out, "{prefix}│   Removed by {name}: {n} rows");
            }
        }
        for key in ["Output", "Sort Key", "Group Key"] {
            if let Some(values) = v.get(key).and_then(Value::as_array) {
                for (idx, item) in values.iter().filter_map(Value::as_str).enumerate() {
                    if idx == 0 {
                        let _ = write!(out, "{prefix}│   {key}: ");
                    } else {
                        out.push_str(" + ");
                    }
                    out.push_str(item);
                }
                if !values.is_empty() {
                    out.push('\n');
                }
            }
        }
    }
}

fn description(node: &str) -> Option<&'static str> {
    Some(match node {
        "Seq Scan" | "Sequence Scan" => {
            "Scans a relation in physical order and applies its filter."
        }
        "Index Scan" => "Locates records in an index and fetches matching table rows.",
        "Index Only Scan" => "Reads covered columns from an index and checks row visibility.",
        "Bitmap Index Scan" => "Builds a bitmap of locations that match an index condition.",
        "Bitmap Heap Scan" => "Visits table pages identified by a bitmap.",
        "Aggregate" | "HashAggregate" | "Hashaggregate" => {
            "Combines input rows into aggregate values for each group."
        }
        "Append" | "Merge Append" => "Combines rows from multiple inputs.",
        "Hash" => "Builds a hash table from the input.",
        "Hash Join" => "Looks up matching rows in a hash table.",
        "Nested Loop" => "Scans the inner input for each outer row.",
        "Merge Join" => "Matches rows from two inputs ordered by the join keys.",
        "CTE Scan" | "CTEScan" => "Reads the results of a common table expression.",
        "Sort" | "Incremental Sort" => "Orders rows by the sort keys.",
        "Limit" => "Returns a bounded range of input rows.",
        "ProjectSet" => "Evaluates set-returning expressions for each input row.",
        "Result" => "Evaluates the result expressions.",
        "Gather" | "Gather Merge" => "Combines rows produced by parallel workers.",
        "Materialize" => "Stores input rows for reuse.",
        _ => return None,
    })
}
