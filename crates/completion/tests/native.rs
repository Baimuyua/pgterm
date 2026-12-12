//! Test data independent of the recorded Python completion suite.
use pgterm_completion::{Catalog, Completer, Relation, Settings};
use pgterm_sql_analysis::meta::{ColumnMetadata, FunctionRow};
use pgterm_terminal::CompletionSource;
use std::collections::HashMap;
use std::{
    env, fs, io,
    path::PathBuf,
    process,
    sync::atomic::{AtomicU64, Ordering},
};

struct TempDir(PathBuf);
impl TempDir {
    fn new() -> Self {
        static INDEX: AtomicU64 = AtomicU64::new(0);
        let path = env::temp_dir().join(format!(
            "pgcli-completion-{}-{}",
            process::id(),
            INDEX.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
}
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn data() -> Catalog {
    let names = [
        ("public", "customers"),
        ("public", "注文明細"),
        ("archive", "orders"),
    ];
    Catalog {
        schemas: vec!["public".into(), "archive".into()],
        search_path: vec!["public".into()],
        relations: names
            .into_iter()
            .map(|(schema, name)| Relation {
                schema: schema.into(),
                name: name.into(),
                view: false,
                columns: ["id", "姓氏", "order_date"]
                    .into_iter()
                    .map(|c| ColumnMetadata::new(c, Some("text".into())))
                    .collect(),
            })
            .collect(),
        ..Catalog::default()
    }
}
fn values(comp: &Completer, line: &str) -> Vec<String> {
    comp.complete(line, line.len(), true)
        .into_iter()
        .map(|item| item.value)
        .collect()
}

#[test]
fn files_and_directory_commands() -> io::Result<()> {
    let temp = TempDir::new();
    let dir = temp.0.join("space directory");
    fs::create_dir(&dir)?;
    fs::create_dir(dir.join("folder"))?;
    fs::write(dir.join("file.sql"), "SELECT 1;")?;
    let c = Completer::default();
    let line = format!(r"\ls {}/f", dir.display());
    assert_eq!(values(&c, &line), ["ile.sql", "older"]);
    assert_eq!(values(&c, &line.replace(r"\ls", r"\cd")), ["older"]);
    assert_eq!(values(&c, &format!(r"\i {}/fi", dir.display())), ["le.sql"]);
    Ok(())
}

#[test]
fn alias_files_and_casing() -> io::Result<()> {
    let temp = TempDir::new();
    let file = temp.0.join("aliases.json");
    let mut settings = Settings {
        generate_aliases: true,
        ..Settings::default()
    };
    assert!(
        settings
            .load_alias_map(&file)
            .unwrap_err()
            .to_string()
            .ends_with("does not exist")
    );
    fs::write(&file, "invalid")?;
    assert!(
        settings
            .load_alias_map(&file)
            .unwrap_err()
            .to_string()
            .ends_with("is not valid json")
    );
    for bom in ["", "\u{feff}"] {
        fs::write(&file, format!(r#"{bom}{{"注文明細":"om","café":"c"}}"#))?;
        settings.load_alias_map(&file)?;
        assert_eq!(settings.alias_map["café"], "c");
    }
    fs::write(&file, "Customers\nOrder_Date\n")?;
    settings.load_casing(&file)?;
    let comp = Completer::new(data(), settings);
    assert_eq!(comp.case("order_date"), "Order_Date");
    assert_eq!(comp.case("id"), "id");
    assert!(values(&comp, "select * from 注").contains(&"\"注文明細\" om".into()));
    assert!(values(&comp, "select * from customers C join cust").contains(&"Customers C2".into()));
    Ok(())
}

#[test]
fn shared_state_and_completion_source() {
    let owner = Completer::new(
        data(),
        Settings {
            search_path_filter: true,
            ..Settings::default()
        },
    );
    let mut editor = owner.clone();
    assert!(!values(&editor, "select * from ").contains(&"orders".into()));
    owner.set_search_path(vec!["archive".into()]);
    assert!(values(&editor, "select * from ").contains(&"orders".into()));
    owner.set_commands(vec![("\\refresh".into(), "刷新".into())]);
    owner.set_formats(vec!["csv".into()]);
    owner.set_named_queries(vec!["customers_in_city".into()]);
    assert_eq!(values(&editor, r"\re"), [r"\refresh"]);
    assert_eq!(values(&editor, r"\n in_city"), ["customers_in_city"]);
    assert_eq!(values(&editor, r"\T c"), ["csv"]);
    owner.record_query("SELECT 1");
    assert!(
        editor
            .complete("cust", 4, false)
            .iter()
            .any(|c| c.value == "customers")
    );
    owner.reset_catalog();
    assert!(
        editor
            .complete("cust", 4, false)
            .iter()
            .all(|c| c.value != "customers")
    );
    assert_eq!(values(&editor, "s")[0], "SELECT");
    assert!(values(&editor, "select * from ").is_empty());
    std::thread::spawn(move || owner.replace_catalog(data()))
        .join()
        .unwrap();
    let before = "select '🌏', c.姓";
    let line = format!("{before} from customers c");
    let items = editor.suggest(&line, before.len(), true);
    assert_eq!(
        items[0].replacement,
        before.len() - "姓".len()..before.len()
    );
    assert_eq!(items[0].value, "\"姓氏\"");
    assert!(editor.suggest(&line, before.len() - 1, true).is_empty());
}

#[test]
fn function_displays_and_defaults() {
    let mut catalog = data();
    let row = FunctionRow {
        schema_name: "public".into(),
        func_name: "customer_query".into(),
        arg_names: Some(vec!["name".into(), "region".into(), "id".into()]),
        arg_types: Some(vec![
            Some("text".into()),
            Some("text".into()),
            Some("int".into()),
        ]),
        arg_defaults: Some("'a,b'::text, NULL::integer".into()),
        ..FunctionRow::default()
    };
    catalog.functions = vec![row.clone().into(), row.into()];
    let c = Completer::new(catalog, Settings::default());
    let line = "select customer_q";
    let result = c.complete(line, line.len(), true);
    assert_eq!(result.len(), 1);
    assert_eq!(
        result[0].value,
        "customer_query(\n    name   := ,\n    region := 'a,b',\n    id     := NULL\n)"
    );
    assert_eq!(
        result[0].display.as_deref(),
        Some("customer_query(name, region, id)")
    );
    assert_eq!(values(&c, r"\df customer_q"), ["customer_query"]);
    assert_eq!(
        values(&c, "drop function customer_q"),
        ["customer_query(name text, region text, id int)"]
    );
}

#[test]
fn incomplete_unicode_statements_have_valid_spans() {
    let c = Completer::new(data(), Settings::default());
    for sql in [
        "WITH 订单 AS (SELECT '🌈' AS 名称) SELECT 订单.* FROM 订单",
        "select $$😎;$$;select a.姓 from customers a",
        r#"select "🌐".* from "注文明細" as "🌐""#,
        r#"\ns test SELECT "姓氏" FROM "注文明細""#,
        "select ';'; /* 分号; */ select $f$SELECT 名称 FROM 表$f$;",
    ] {
        for cursor in (0..=sql.len()).filter(|i| sql.is_char_boundary(*i)) {
            for item in c.complete(sql, cursor, true) {
                assert!(sql.get(item.replacement.clone()).is_some());
                assert_eq!(item.replacement.end, cursor);
            }
        }
    }
}

#[test]
fn catalog_refresh_invalidates_smart_and_prefix_indexes() {
    let settings = Settings {
        casing: HashMap::from([("customers".to_owned(), "Customers".to_owned())]),
        alias_map: HashMap::from([("Customers".to_owned(), "buyer".to_owned())]),
        ..Settings::default()
    };
    let comp = Completer::new(data(), settings);
    let prefix = |word: &str| {
        comp.complete(word, word.len(), false)
            .into_iter()
            .map(|v| v.value)
            .collect::<Vec<_>>()
    };
    let mut updated = data();
    updated.relations[0].name = "invoices".to_owned();
    assert_eq!(values(&comp, "select * from buyer"), ["Customers"]);
    assert_eq!(prefix("CuStOm"), ["Customers"]);
    comp.replace_catalog(updated);
    assert!(values(&comp, "select * from buyer").is_empty());
    assert!(prefix("CuStOm").is_empty());
    assert_eq!(values(&comp, "select * from inv"), ["invoices"]);
    assert_eq!(prefix("INVOI"), ["invoices"]);
    comp.reset_catalog();
    assert!(values(&comp, "select * from inv").is_empty());
    assert!(prefix("INVOI").is_empty());
}
