//! Render the result sets for \d[+] pattern in catalog order.
mod footer;
use crate::{
    Command, Output,
    catalog::{db_error, patterns, query},
};
use postgres::{Client, Row};

struct Relation<'a> {
    oid: u32,
    schema: &'a str,
    name: &'a str,
    kind: &'a str,
    options: &'a str,
    of_type: &'a str,
    has_oids: bool,
    partition: bool,
    indexes: bool,
    checks: bool,
    rules: bool,
    triggers: bool,
    verbose: bool,
}

impl<'a> Relation<'a> {
    fn read(r: &'a Row, verbose: bool) -> Result<Self, postgres::Error> {
        Ok(Self {
            oid: r.try_get(0)?,
            schema: r.try_get(1)?,
            name: r.try_get(2)?,
            kind: r.try_get(3)?,
            options: r.try_get(4)?,
            of_type: r.try_get(5)?,
            has_oids: r.try_get(6)?,
            partition: r.try_get(7)?,
            indexes: r.try_get(8)?,
            checks: r.try_get(9)?,
            rules: r.try_get(10)?,
            triggers: r.try_get(11)?,
            verbose,
        })
    }

    fn columns(&self, client: &mut Client) -> Result<Output, String> {
        let sequence = if self.kind == "S" {
            // Values come from the sequence itself. Names are from pg_class and
            // must be quoted even when they contain dots or double quotes.
            let quote = |s: &str| format!("\"{}\"", s.replace('"', "\"\""));
            let sql = format!("SELECT * FROM {}.{}", quote(self.schema), quote(self.name));
            query(client, &sql, &[])?.rows.pop().unwrap_or_default()
        } else {
            Vec::new()
        };
        let mut fields = String::new();
        match self.kind {
            "r" | "p" | "v" | "m" | "f" | "c" => fields.push_str(include_str!("sql/modifiers.sql")),
            "S" => fields.push_str(r#",NULL::text AS "Value""#),
            "i" => fields.push_str(
                r#",pg_catalog.pg_get_indexdef(a.attrelid,a.attnum,true) AS "Definition""#,
            ),
            _ => (),
        }
        if self.kind == "f" {
            // pgspecial 2.2.1 emits the column's ordinal here.
            fields.push_str(r#",8 AS "FDW Options""#);
        }
        if self.verbose {
            fields.push_str(
                r#",CASE a.attstorage WHEN 'p' THEN 'plain' WHEN 'm' THEN 'main'
                WHEN 'x' THEN 'extended' WHEN 'e' THEN 'external' ELSE '???' END AS "Storage""#,
            );
            if matches!(self.kind, "r" | "m" | "f") {
                fields.push_str(r#",NULLIF(a.attstattarget,-1) AS "Stats target""#);
            }
            if matches!(self.kind, "r" | "v" | "m" | "c" | "f") {
                fields.push_str(
                    r#",pg_catalog.col_description(a.attrelid,a.attnum) AS "Description""#,
                );
            }
        }
        let sql = format!(
            r#"SELECT a.attname AS "Column",
            pg_catalog.format_type(a.atttypid,a.atttypmod) AS "Type" {fields}
            FROM pg_catalog.pg_attribute a
            LEFT JOIN pg_catalog.pg_type t ON t.oid=a.atttypid
            LEFT JOIN pg_catalog.pg_collation c ON c.oid=a.attcollation AND a.attcollation<>t.typcollation
            LEFT JOIN LATERAL (SELECT substring(pg_catalog.pg_get_expr(d.adbin,d.adrelid,true) FOR 128) AS expr
                FROM pg_catalog.pg_attrdef d WHERE d.adrelid=a.attrelid AND d.adnum=a.attnum AND a.atthasdef) def ON TRUE
            WHERE a.attrelid=$1 AND a.attnum>0 AND NOT a.attisdropped ORDER BY a.attnum"#
        );
        let mut out = query(client, &sql, &[&self.oid])?;
        for (row, value) in out.rows.iter_mut().zip(sequence) {
            row[2] = value;
        }
        out.status = footer::render(client, self)?;
        Ok(out)
    }
}

pub(crate) fn run(client: &mut Client, cmd: &Command) -> Result<Vec<Output>, String> {
    let (schema, name) = patterns(&cmd.pattern);
    let rows=client.query("SELECT c.oid,n.nspname,c.relname,c.relkind::text,
       COALESCE(pg_catalog.array_to_string(c.reloptions || ARRAY(SELECT 'toast.' || x
           FROM pg_catalog.unnest(tc.reloptions) x), ', '),''),
       CASE WHEN c.reloftype=0 THEN '' ELSE c.reloftype::pg_catalog.regtype::text END,
       COALESCE((pg_catalog.to_jsonb(c)->>'relhasoids')::boolean,false),
       c.relispartition,c.relhasindex,c.relchecks>0,c.relhasrules,c.relhastriggers
       FROM pg_catalog.pg_class c
       JOIN pg_catalog.pg_namespace n ON n.oid=c.relnamespace
       LEFT JOIN pg_catalog.pg_class tc ON tc.oid=c.reltoastrelid
       WHERE (CASE WHEN $1::text IS NULL THEN pg_catalog.pg_table_is_visible(c.oid) ELSE n.nspname ~ $1 END)
         AND ($2::text IS NULL OR c.relname ~ $2) ORDER BY 2,3", &[&schema,&name]).map_err(db_error)?;
    if rows.is_empty() {
        return Ok(vec![Output::message(format!(
            "Did not find any relation named {}.",
            cmd.pattern
        ))]);
    }
    rows.iter()
        .map(|row| {
            Relation::read(row, cmd.verbose)
                .map_err(db_error)?
                .columns(client)
        })
        .collect()
}
