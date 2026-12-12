//! Run with `cargo bench --locked --bench hot_paths`. No server or TTY needed.
use pgterm::output::{Format, Table};
use pgterm_completion::{Catalog, Completer, Relation, Settings};
use pgterm_sql_analysis::lexer::{Kind, tokens};
use std::{
    hint::black_box,
    time::{Duration, Instant},
};

// Measure repeated batches so the timer is also useful for sub-microsecond lookups.
fn measure<T>(label: &str, mut run: impl FnMut() -> T) {
    black_box(run());
    let batch = |n, run: &mut dyn FnMut() -> T| {
        let start = Instant::now();
        for _ in 0..n {
            black_box(run());
        }
        start.elapsed()
    };
    let mut n = 1;
    while batch(n, &mut run) < Duration::from_millis(15) {
        n *= 2;
    }
    let mut samples: [_; 9] = std::array::from_fn(|_| batch(n, &mut run) / n);
    samples.sort_unstable();
    println!("{label:<30} {:>12.3} µs/op", samples[4].as_secs_f64() * 1e6);
}

fn render_results() {
    let table = Table {
        headers: ["id", "city", "note", "active", "total"]
            .map(String::from)
            .into(),
        types: vec![23, 25, 25, 16, 701],
        rows: (0..10_000)
            .map(|i| {
                vec![
                    Some(i.to_string()),
                    Some("上海".into()),
                    (i % 5 != 0).then(|| format!("item, \"{i}\"")),
                    Some("True".into()),
                    Some("1234.56".into()),
                ]
            })
            .collect(),
        status: "SELECT 10000".into(),
        ..Table::default()
    };
    for name in ["psql", "csv", "jsonl", "vertical"] {
        let format = Format {
            name,
            null: "<null>",
            tuples: false,
            expanded: false,
            terminal_width: None,
            max_field_width: Some(500),
            integer_format: "",
            float_format: "",
            date_formats: &[],
        };
        measure(&format!("render/{name} 10000 rows"), || {
            format.render(black_box(&table), "SELECT * FROM orders")
        });
    }
}

fn completion() {
    let catalog = Catalog {
        search_path: vec!["public".into()],
        relations: (0..10_000)
            .map(|i| Relation {
                schema: "public".into(),
                name: format!("orders_{i:05}"),
                ..Relation::default()
            })
            .collect(),
        ..Catalog::default()
    };
    let engine = Completer::new(catalog, Settings::default());
    let sql = "SELECT * FROM orders_098";
    for (mode, smart) in [("smart", true), ("prefix", false)] {
        assert!(!engine.complete(sql, sql.len(), smart).is_empty());
        measure(&format!("complete/{mode} 10000 tables"), || {
            engine.complete(black_box(sql), sql.len(), smart)
        });
    }
    let queries: Vec<_> = (0..100)
        .map(|i| format!("SELECT id FROM orders WHERE id > {i} ORDER BY id LIMIT 10"))
        .collect();
    measure("history 100 queries", || {
        engine.load_history(black_box(&queries))
    });
}

fn scan_batch() {
    let sql = "SELECT '上海', o.id FROM orders o WHERE id = 42; -- 行\n".repeat(1000);
    measure("scan 1000 statements", || {
        tokens(black_box(&sql))
            .filter(|token| token.kind == Kind::Word)
            .count()
    });
}

fn main() {
    // Keep `cargo test --all-targets` fast in debug builds.
    if !cfg!(debug_assertions) {
        render_results();
        completion();
        scan_batch();
    }
}
