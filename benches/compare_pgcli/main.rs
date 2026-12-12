//! Run via scripts/check-postgres.sh --compare-pgcli. Only the CSV goes to stdout.
mod measure;

use std::{env, fs, path::PathBuf, process};

const ROUNDS: usize = 10;
const WIDE: &str = r#"SELECT n AS id, '上海' AS city,
    CASE WHEN n % 5 <> 0 THEN 'item, "' || n || '"' END AS note,
    TRUE AS active, 123456 AS cents FROM generate_series(1, 50000) AS n"#;
const LARGE: &str = "SELECT v, repeat('x', 64) AS text FROM generate_series(1, 200000) v";

struct Comparison {
    clients: [PathBuf; 2],
    home: PathBuf,
}

impl Drop for Comparison {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.home);
    }
}

impl Comparison {
    fn warm_up(&self, name: &str, args: &[&str], rows: usize, statements: usize) {
        let [original, rust] = self
            .clients
            .each_ref()
            .map(|bin| measure::run(&self.home, bin, args, false));
        let text = std::str::from_utf8(&original).unwrap();
        if rows == 0 {
            let version = std::str::from_utf8(&rust).unwrap();
            assert!(
                text.starts_with("Version: ") && text != version,
                "expected the original Python pgcli"
            );
            eprintln!("pgcli {}\npgterm {}", text.trim(), version.trim());
        } else {
            assert!(
                original == rust,
                "{name}: stdout differs, refusing to compare"
            );
            let status = format!("SELECT {rows}");
            assert_eq!(
                text.lines().filter(|s| *s == status).count(),
                statements,
                "{name}"
            );
            eprintln!("{name}: {} identical bytes", original.len());
        }
    }

    fn compare(&self, name: &str, args: &[&str], rows: usize, statements: usize) {
        self.warm_up(name, args, rows, statements);
        let mut samples = [[0.0; ROUNDS]; 4];
        for round in 0..ROUNDS {
            // Alternate which client runs first, keeping each pair together.
            for i in [round % 2, 1 - round % 2] {
                let raw = measure::run(&self.home, &self.clients[i], args, true);
                let [ms, mib]: [f64; 2] = serde_json::from_slice(&raw).unwrap();
                samples[i][round] = ms;
                samples[2 + i][round] = mib;
            }
            let [py_ms, rs_ms, py_rss, rs_rss] = samples.each_ref().map(|s| s[round]);
            println!(
                "{name},{},{py_ms:.6},{rs_ms:.6},{py_rss:.6},{rs_rss:.6}",
                round + 1
            );
        }
        let [py_ms, rs_ms, py_rss, rs_rss] = samples.map(|mut s| {
            s.sort_unstable_by(f64::total_cmp);
            (s[(ROUNDS - 1) / 2] + s[ROUNDS / 2]) / 2.0
        });
        eprintln!(
            "{name}: {py_ms:.2} → {rs_ms:.2} ms ({:.2}×), {py_rss:.2} → {rs_rss:.2} MiB ({:+.1}%)",
            py_ms / rs_ms,
            (rs_rss / py_rss - 1.0) * 100.0
        );
    }
}

fn main() {
    if env::args_os().nth(1).is_some_and(|s| s == "--measure") {
        return measure::measure_child();
    }
    let Some(pgcli) = env::var_os("PGCLI_BENCH_BIN") else {
        eprintln!("Skipping pgcli comparison. Run scripts/check-postgres.sh --compare-pgcli");
        return;
    };
    let clients = [
        fs::canonicalize(pgcli).unwrap(),
        PathBuf::from(env!("CARGO_BIN_EXE_pgterm")),
    ];
    let home = env::temp_dir().join(format!("pgterm-bench-{}", process::id()));
    fs::create_dir(&home).unwrap();
    let bench = Comparison { clients, home };
    fs::write(
        bench.home.join("config"),
        "[main]\nkeyring = False\nuse_local_timezone = False\ntiming = False\n\
         enable_pager = False\nlog_level = NONE\n",
    )
    .unwrap();

    println!("case,round,pgcli_ms,pgterm_ms,pgcli_rss_mib,pgterm_rss_mib");
    bench.compare("version", &["--version"], 0, 0);
    bench.compare("select_1", &["--row-limit", "0", "-c", "SELECT 1"], 1, 1);
    let batch: String = (1..=100).map(|n| format!("SELECT {n};\n")).collect();
    bench.compare("batch_100", &["--row-limit", "0", "-c", &batch], 1, 100);
    for format in ["psql", "csv", "jsonl"] {
        let mode = format!(r"\T {format}");
        bench.compare(
            format,
            &["--row-limit", "0", "-c", &mode, "-c", WIDE],
            50000,
            1,
        );
    }
    for (name, limit, rows) in [("full", "0", 200000), ("limited", "1000", 1000)] {
        bench.compare(name, &["--row-limit", limit, "-c", LARGE], rows, 1);
    }
}
