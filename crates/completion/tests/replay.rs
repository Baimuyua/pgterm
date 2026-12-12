use pgterm_completion::{Catalog, Completer, Settings};
use serde::Deserialize;
use std::collections::BTreeMap;

type Request = (usize, usize, usize, String, usize, bool, usize);
type Expected = (String, String, String, usize);

#[derive(Deserialize)]
struct Config {
    #[serde(flatten)]
    settings: Settings,
    queries: Vec<(String, bool)>,
}

#[derive(Deserialize)]
struct Corpus {
    catalogs: Vec<Catalog>,
    settings: Vec<Config>,
    commands: Vec<Vec<(String, String)>>,
    cases: Vec<Request>,
    items: Vec<Expected>,
    outputs: Vec<Vec<usize>>,
}

#[test]
fn original_completion_callers() {
    let corpus: Corpus = serde_json::from_str(include_str!("callers.json")).unwrap();
    let mut failures = 0;
    let mut examples = BTreeMap::new();
    let mut engines = BTreeMap::new();
    for (cat, config, commands, sql, cursor, smart, expected) in &corpus.cases {
        let engine = engines.entry((cat, config, commands)).or_insert_with(|| {
            let e = Completer::new(
                corpus.catalogs[*cat].clone(),
                corpus.settings[*config].settings.clone(),
            );
            e.set_commands(corpus.commands[*commands].clone());
            for (sql, init) in &corpus.settings[*config].queries {
                if *init {
                    e.load_history(std::slice::from_ref(sql))
                } else {
                    e.record_query(sql)
                }
            }
            e
        });
        let actual = engine
            .complete(sql, *cursor, *smart)
            .into_iter()
            .map(|c| {
                assert_eq!(c.replacement.end, *cursor);
                let display = c.display.unwrap_or_else(|| c.value.clone());
                (
                    c.value,
                    display,
                    c.description.unwrap_or_default(),
                    c.replacement.start,
                )
            })
            .collect::<Vec<_>>();
        let wanted = corpus.outputs[*expected]
            .iter()
            .map(|i| &corpus.items[*i])
            .collect::<Vec<_>>();
        if !actual.iter().eq(wanted.iter().copied()) {
            failures += 1;
            let i = actual
                .iter()
                .zip(&wanted)
                .take_while(|(a, b)| *a == **b)
                .count();
            examples.entry(sql).or_insert_with(|| {
                format!(
                    "catalog {cat} settings {config} item {i}, expected {} {:?}, got {} {:?}",
                    wanted.len(),
                    wanted.get(i),
                    actual.len(),
                    actual.get(i)
                )
            });
        }
    }
    for (sql, diff) in examples {
        eprintln!("{sql:?} {diff}");
    }
    assert_eq!(failures, 0, "{} requests compared", corpus.cases.len());
}
