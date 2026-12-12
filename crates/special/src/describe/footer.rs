use super::Relation;
use crate::catalog::db_error;
use postgres::Client;

struct Footer<'a> {
    client: &'a mut Client,
    oid: u32,
    text: String,
}

impl Footer<'_> {
    fn lines(&mut self, sql: &str) -> Result<Vec<String>, String> {
        self.client
            .query(sql, &[&self.oid])
            .map_err(db_error)?
            .iter()
            .map(|row| row.try_get(0).map_err(db_error))
            .collect()
    }

    fn section(&mut self, heading: &str, sql: &str) -> Result<(), String> {
        let rows = self.lines(sql)?;
        if !rows.is_empty() {
            self.text.push_str(heading);
            self.text.push_str(&rows.join("\n"));
            self.text.push('\n');
        }
        Ok(())
    }

    fn table(&mut self, rel: &Relation) -> Result<(), String> {
        if rel.indexes {
            self.section("Indexes:\n", include_str!("../sql/indexes.sql"))?;
        }
        if rel.checks {
            self.section(
                "Check constraints:\n",
                r#"SELECT '    "' || conname || '" ' || pg_catalog.pg_get_constraintdef(oid,true)
                FROM pg_catalog.pg_constraint WHERE conrelid=$1 AND contype='c' ORDER BY conname"#,
            )?;
        }
        if rel.triggers {
            self.section(
                "Foreign-key constraints:\n",
                r#"SELECT '    "' || conname || '" ' || pg_catalog.pg_get_constraintdef(oid,true)
                FROM pg_catalog.pg_constraint WHERE conrelid=$1 AND contype='f' ORDER BY conname"#,
            )?;
            self.section("Referenced by:\n", r#"SELECT '    TABLE "' || conrelid::pg_catalog.regclass::text || '" CONSTRAINT "'
                || conname || '" ' || pg_catalog.pg_get_constraintdef(oid,true)
                FROM pg_catalog.pg_constraint WHERE confrelid=$1 AND contype='f' ORDER BY conrelid"#)?;
        }
        if rel.rules && rel.kind != "m" {
            let rows = self.lines(
                "SELECT '    ' || trim(trailing ';' from pg_catalog.pg_get_ruledef(oid,true))
                FROM pg_catalog.pg_rewrite WHERE ev_class=$1 ORDER BY rulename",
            )?;
            if !rows.is_empty() {
                self.text.push_str("Rules:");
                self.text.push_str(&rows.concat());
            }
        }
        if rel.partition {
            self.section("Partition of: ",r#"SELECT pg_catalog.quote_ident(n.nspname) || '.' ||
                pg_catalog.quote_ident(c.relname) || ' ' || pg_catalog.pg_get_expr(ch.relpartbound,ch.oid,true)
                || E'\nPartition constraint: ' || COALESCE(pg_catalog.pg_get_partition_constraintdef(ch.oid),'None')
                FROM pg_catalog.pg_inherits i JOIN pg_catalog.pg_class c ON c.oid=i.inhparent
                JOIN pg_catalog.pg_namespace n ON n.oid=c.relnamespace
                JOIN pg_catalog.pg_class ch ON ch.oid=i.inhrelid WHERE i.inhrelid=$1"#)?;
        }
        if rel.kind == "p" {
            self.section("Partition key: ", "SELECT pg_catalog.pg_get_partkeydef($1)")?;
            let rows=self.lines("SELECT pg_catalog.quote_ident(n.nspname) || '.' ||
                pg_catalog.quote_ident(c.relname) || ' ' || pg_catalog.pg_get_expr(c.relpartbound,c.oid,true)
                FROM pg_catalog.pg_inherits i JOIN pg_catalog.pg_class c ON c.oid=i.inhrelid
                JOIN pg_catalog.pg_namespace n ON n.oid=c.relnamespace WHERE i.inhparent=$1 ORDER BY 1")?;
            if !rows.is_empty() {
                if rel.verbose {
                    self.text
                        .push_str(&format!("Partitions: {}\n", rows.join("\n            ")));
                } else {
                    self.text.push_str(&format!(
                        "Number of partitions {}: (Use \\d+ to list them.)\n",
                        rows.len()
                    ));
                }
            }
        }
        Ok(())
    }

    fn inheritance(&mut self, rel: &Relation) -> Result<(), String> {
        if rel.kind == "f" {
            self.section("Server: ",r#"SELECT s.srvname || COALESCE(E'\nFDW Options: (' ||
                NULLIF(pg_catalog.array_to_string(ARRAY(SELECT pg_catalog.quote_ident(option_name) || ' ' ||
                    pg_catalog.quote_literal(option_value) FROM pg_catalog.pg_options_to_table(ftoptions)), ', '),'') || ')','')
                FROM pg_catalog.pg_foreign_table f JOIN pg_catalog.pg_foreign_server s ON f.ftserver=s.oid
                WHERE f.ftrelid=$1"#)?;
        }
        if !rel.partition {
            let parents = self.lines(
                "SELECT inhparent::pg_catalog.regclass::text FROM pg_catalog.pg_inherits
                WHERE inhrelid=$1 ORDER BY inhseqno",
            )?;
            if !parents.is_empty() {
                self.text
                    .push_str(&format!("Inherits: {}\n", parents.join(",\n          ")));
            }
        }
        let children = self.lines(
            "SELECT inhrelid::pg_catalog.regclass::text FROM pg_catalog.pg_inherits
            WHERE inhparent=$1 ORDER BY 1",
        )?;
        if !children.is_empty() {
            if rel.verbose {
                self.text.push_str(&format!(
                    "Child tables: {}\n",
                    children.join(",\n              ")
                ));
            } else {
                self.text.push_str(&format!(
                    "Number of child tables: {} (Use \\d+ to list them.)\n",
                    children.len()
                ));
            }
        }
        if !rel.of_type.is_empty() {
            self.text
                .push_str(&format!("Typed table of type: {}\n", rel.of_type));
        }
        if rel.verbose && rel.kind != "m" {
            self.text.push_str(if rel.has_oids {
                "Has OIDs: yes\n"
            } else {
                "Has OIDs: no\n"
            });
        }
        Ok(())
    }
}

pub(super) fn render(client: &mut Client, rel: &Relation) -> Result<String, String> {
    let mut f = Footer {
        client,
        oid: rel.oid,
        text: String::new(),
    };
    match rel.kind {
        "i" => f.section("", include_str!("../sql/index.sql"))?,
        "S" => {
            let owners=f.lines("SELECT pg_catalog.quote_ident(n.nspname) || '.' || pg_catalog.quote_ident(c.relname)
                || '.' || pg_catalog.quote_ident(a.attname) FROM pg_catalog.pg_class c
                JOIN pg_catalog.pg_depend d ON c.oid=d.refobjid
                JOIN pg_catalog.pg_namespace n ON n.oid=c.relnamespace
                JOIN pg_catalog.pg_attribute a ON a.attrelid=c.oid AND a.attnum=d.refobjsubid
                WHERE d.classid='pg_catalog.pg_class'::pg_catalog.regclass
                AND d.refclassid='pg_catalog.pg_class'::pg_catalog.regclass AND d.objid=$1 AND d.deptype='a'")?;
            if let Some(owner) = owners.first() {
                f.text.push_str(&format!("Owned by: {owner}"));
            }
        }
        "r" | "p" | "m" | "f" => f.table(rel)?,
        _ => (),
    }
    if matches!(rel.kind, "v" | "m") && rel.verbose {
        f.section(
            "View definition:\n",
            "SELECT pg_catalog.pg_get_viewdef($1::oid,true) || ' '",
        )?;
        if rel.rules {
            f.section("Rules:\n","SELECT ' ' || trim(trailing ';' from pg_catalog.pg_get_ruledef(oid,true))
               FROM pg_catalog.pg_rewrite WHERE ev_class=$1 AND rulename<>'_RETURN' ORDER BY rulename")?;
        }
    }
    if rel.triggers {
        f.section("Triggers:\n","SELECT '    ' || pg_catalog.regexp_replace(pg_catalog.pg_get_triggerdef(oid,true),'^.*? TRIGGER ','')
            FROM pg_catalog.pg_trigger WHERE tgrelid=$1 AND NOT tgisinternal AND tgenabled='O' ORDER BY tgname")?;
    }
    if matches!(rel.kind, "r" | "m" | "f") {
        f.inheritance(rel)?;
    }
    if rel.verbose && !rel.options.is_empty() {
        f.text.push_str(&format!("Options: {}\n", rel.options));
    }
    Ok(f.text)
}
