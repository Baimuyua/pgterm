//! Run with scripts/check-postgres.sh against a disposable local server.
use pgterm_completion::{Catalog, Completer, Settings};
use postgres::{Client, NoTls};
use std::env;

#[test]
#[ignore = "requires a disposable PostgreSQL database"]
fn live_catalog() -> Result<(), Box<dyn std::error::Error>> {
    let mut client = Client::configure()
        .host("127.0.0.1")
        .user("postgres")
        .dbname("postgres")
        .port(env::var("PGCLI_TEST_PORT")?.parse()?)
        .password(env::var("PGCLI_TEST_PASSWORD")?)
        .connect(NoTls)?;
    client.batch_execute(r#"
        BEGIN;
        CREATE SCHEMA reporting;
        CREATE TYPE reporting.order_state AS ENUM ('new', 'paid');
        CREATE TABLE public.customers (customer_id integer, region integer, "姓名" text, PRIMARY KEY(customer_id,region));
        CREATE TABLE reporting.orders (id serial PRIMARY KEY, cust_id integer, home integer, state reporting.order_state,
            FOREIGN KEY(cust_id,home) REFERENCES public.customers(customer_id,region));
        CREATE VIEW reporting.order_ids AS SELECT id FROM reporting.orders;
        CREATE FUNCTION public.display_name(first_name text, last_name text DEFAULT 'x') RETURNS text LANGUAGE SQL AS
            $$ SELECT First_Name || last_name $$;
        CREATE FUNCTION public.addresses() RETURNS TABLE(street text, postcode integer)
            LANGUAGE SQL AS $$ SELECT 'Main St'::text, 123 $$;
        SET LOCAL search_path TO public,reporting;
    "#)?;
    let mut settings = Settings::default();
    let temp = env::temp_dir().join(format!("pgcli-completion-casing-{}", std::process::id()));
    std::fs::create_dir(&temp)?;
    let file = temp.join("casing");
    settings.generate_casing_file(&mut client, &file)?;
    assert_eq!(
        settings.casing.get("first_name").map(String::as_str),
        Some("First_Name")
    );
    std::fs::write(&file, "UserOverride")?;
    settings.generate_casing_file(&mut client, &file)?;
    assert_eq!(std::fs::read_to_string(&file)?, "UserOverride");
    std::fs::remove_file(file)?;
    std::fs::remove_dir(temp)?;
    let cat = Catalog::load(&mut client)?;
    assert_eq!(cat.search_path, Catalog::current_search_path(&mut client)?);
    assert!(cat.search_path.iter().any(|s| s == "reporting"));
    assert!(
        cat.datatypes
            .contains(&("reporting".into(), "order_state".into()))
    );
    assert!(
        cat.relations
            .iter()
            .any(|t| t.name == "order_ids" && t.view)
    );
    assert!(cat.databases.iter().any(|db| db == "postgres"));
    let engine = Completer::new(cat, Settings::default());
    let check = |request: &str, expected: &str| {
        let (before, after) = request.split_once('|').unwrap();
        let candidates = engine.complete(&format!("{before}{after}"), before.len(), true);
        assert!(
            candidates.iter().any(|c| c.value == expected),
            "{request:?} missing {expected:?}: {:?}",
            candidates
                .iter()
                .take(5)
                .map(|c| &c.value)
                .collect::<Vec<_>>()
        );
    };
    check(
        "select * from customers c join orders o on |",
        "o.cust_id = c.customer_id",
    );
    check(
        "select * from customers c join orders o on |",
        "o.home = c.region",
    );
    check("select c.姓| from customers c", r#""姓名""#);
    check("insert into orders(*|)", "cust_id, home, state");
    check(
        "select display_n|",
        "display_name(first_name := , last_name := 'x')",
    );
    check("select a.| from addresses() a", "postcode");
    client.batch_execute("ROLLBACK")?;
    Ok(())
}
