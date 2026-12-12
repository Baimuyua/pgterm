//! Catalog queries use typed parameters for every pattern, including schema
//! names. SQL fragments selected by the command come from this module only.
use crate::{Command, Output};
use postgres::{
    Client, Error, Row,
    types::{ToSql, Type},
};

pub(crate) fn db_error(e: Error) -> String {
    e.as_db_error()
        .map_or_else(|| e.to_string(), |d| d.message().to_owned())
}

fn cell(row: &Row, i: usize) -> Result<Option<String>, Error> {
    macro_rules! as_string {
        ($t:ty) => {
            row.try_get::<_, Option<$t>>(i)
                .map(|value| value.map(|v| v.to_string()))
        };
    }
    match *row.columns()[i].type_() {
        Type::OID => as_string!(u32),
        Type::INT2 => as_string!(i16),
        Type::INT4 => as_string!(i32),
        Type::INT8 => as_string!(i64),
        Type::BOOL => row
            .try_get::<_, Option<bool>>(i)
            .map(|v| v.map(|v| if v { "True" } else { "False" }.into())),
        Type::CHAR => row
            .try_get::<_, Option<i8>>(i)
            .map(|v| v.map(|v| char::from(v as u8).to_string())),
        Type::NAME_ARRAY => row
            .try_get::<_, Option<Vec<String>>>(i)
            .map(|v| v.map(|names| format!("{{{}}}", names.join(",")))),
        _ => row.try_get(i),
    }
}

pub(crate) fn query(
    client: &mut Client,
    sql: &str,
    params: &[&(dyn ToSql + Sync)],
) -> Result<Output, String> {
    let statement = client.prepare(sql).map_err(db_error)?;
    let headers = statement
        .columns()
        .iter()
        .map(|c| c.name().to_owned())
        .collect();
    let rows = client
        .query(&statement, params)
        .map_err(db_error)?
        .iter()
        .map(|row| {
            (0..row.len())
                .map(|i| cell(row, i))
                .collect::<Result<Vec<_>, _>>()
        })
        .collect::<Result<Vec<_>, _>>()
        .map_err(db_error)?;
    Ok(Output {
        title: String::new(),
        status: format!("SELECT {}", rows.len()),
        rows,
        headers,
    })
}

pub(crate) fn patterns(pattern: &str) -> (Option<String>, Option<String>) {
    split_patterns(pattern, false)
}

pub(crate) fn split_patterns(pattern: &str, operator: bool) -> (Option<String>, Option<String>) {
    let mut schema = None;
    let mut name = String::new();
    let mut quoted = false;
    let mut chars = pattern.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '"' if quoted && chars.next_if_eq(&'"').is_some() => name.push('"'),
            '"' => quoted = !quoted,
            '.' if !quoted => schema = Some(std::mem::take(&mut name)),
            '*' if !quoted => name.push_str(".*"),
            '?' if !quoted => name.push('.'),
            c if !quoted && c.is_uppercase() => name.extend(c.to_lowercase()),
            c => {
                if c == '$' || (quoted || operator) && r"|*+?()[]{}.^\".contains(c) {
                    name.push('\\');
                }
                name.push(c);
            }
        }
    }
    let anchor = |s: String| (!s.is_empty()).then(|| format!("^({s})$"));
    (schema.and_then(anchor), anchor(name))
}

pub(crate) fn run(client: &mut Client, cmd: &Command) -> Result<Option<Vec<Output>>, String> {
    let (schema, name) = patterns(&cmd.pattern);
    let one: &[&(dyn ToSql + Sync)] = &[&name];
    let both: &[&(dyn ToSql + Sync)] = &[&schema, &name];
    let extra = |fields: &'static str| if cmd.verbose { fields } else { "" };
    let out = match cmd.name {
        r"\d" | r"\dt" | r"\dv" | r"\di" | r"\ds" | r"\dm" | r"\dE" => {
            let kinds = match cmd.name {
                r"\dt" => "rp",
                r"\dv" => "vs",
                r"\di" => "is",
                r"\ds" => "Ss",
                r"\dm" => "ms",
                r"\dE" => "f",
                _ => "rpvmSf",
            };
            let schema = if cmd.name == r"\dE" { None } else { schema };
            let sql = format!(
                r#"SELECT n.nspname AS "Schema", c.relname AS "Name",
                CASE c.relkind WHEN 'r' THEN 'table' WHEN 'v' THEN 'view'
                WHEN 'p' THEN 'partitioned table' WHEN 'm' THEN 'materialized view'
                WHEN 'i' THEN 'index' WHEN 'S' THEN 'sequence' WHEN 's' THEN 'special'
                WHEN 'f' THEN 'foreign table' END AS "Type",
                pg_catalog.pg_get_userbyid(c.relowner) AS "Owner" {}
                FROM pg_catalog.pg_class c JOIN pg_catalog.pg_namespace n ON n.oid=c.relnamespace
                WHERE position(c.relkind::text in $3::text)>0
                  AND (CASE WHEN $1::text IS NULL THEN n.nspname NOT IN ('pg_catalog','information_schema')
                    AND n.nspname !~ '^pg_toast' AND pg_catalog.pg_table_is_visible(c.oid)
                    ELSE n.nspname ~ $1 END)
                  AND ($2::text IS NULL OR c.relname ~ $2) ORDER BY 1,2"#,
                extra(
                    r#", pg_catalog.pg_size_pretty(pg_catalog.pg_table_size(c.oid)) AS "Size",
                    pg_catalog.obj_description(c.oid,'pg_class') AS "Description""#
                )
            );
            query(client, &sql, &[&schema, &name, &kinds])?
        }
        r"\l" => query(
            client,
            &format!(
                r#"SELECT d.datname AS "Name",
            pg_catalog.pg_get_userbyid(d.datdba) AS "Owner", pg_catalog.pg_encoding_to_char(d.encoding) AS "Encoding",
            d.datcollate AS "Collate", d.datctype AS "Ctype",
            pg_catalog.array_to_string(d.datacl,E'\n') AS "Access privileges" {}
            FROM pg_catalog.pg_database d JOIN pg_catalog.pg_tablespace t ON d.dattablespace=t.oid
            WHERE $1::text IS NULL OR d.datname ~ $1 ORDER BY 1"#,
                extra(
                    r#", CASE WHEN pg_catalog.has_database_privilege(d.datname,'CONNECT')
                THEN pg_catalog.pg_size_pretty(pg_catalog.pg_database_size(d.datname)) ELSE 'No Access' END AS "Size",
                t.spcname AS "Tablespace", pg_catalog.shobj_description(d.oid,'pg_database') AS "Description""#
                )
            ),
            one,
        )?,
        r"\du" => query(
            client,
            &format!(
                r#"SELECT r.rolname,r.rolsuper,r.rolinherit,r.rolcreaterole,r.rolcreatedb,
             r.rolcanlogin,r.rolconnlimit,r.rolvaliduntil::text AS rolvaliduntil,
             ARRAY(SELECT b.rolname FROM pg_catalog.pg_auth_members m JOIN pg_catalog.pg_roles b ON m.roleid=b.oid
                   WHERE m.member=r.oid) AS memberof, {} r.rolreplication
             FROM pg_catalog.pg_roles r WHERE $1::text IS NULL OR r.rolname ~ $1 ORDER BY 1"#,
                extra("pg_catalog.shobj_description(r.oid,'pg_authid') AS description,")
            ),
            one,
        )?,
        r"\db" => query(
            client,
            r#"SELECT n.spcname AS "Name", pg_catalog.pg_get_userbyid(n.spcowner) AS "Owner",
             pg_catalog.pg_tablespace_location(n.oid) AS "Location" FROM pg_catalog.pg_tablespace n
             WHERE $1::text IS NULL OR n.spcname ~ $1 ORDER BY 1"#,
            one,
        )?,
        r"\dn" => query(
            client,
            &format!(
                r#"SELECT n.nspname AS "Name",pg_catalog.pg_get_userbyid(n.nspowner) AS "Owner" {}
            FROM pg_catalog.pg_namespace n WHERE CASE WHEN $1::text IS NULL THEN
            n.nspname !~ '^pg_' AND n.nspname <> 'information_schema' ELSE n.nspname ~ $1 END ORDER BY 1"#,
                extra(
                    r#",pg_catalog.array_to_string(n.nspacl,E'\n') AS "Access privileges",
                 pg_catalog.obj_description(n.oid,'pg_namespace') AS "Description""#
                )
            ),
            one,
        )?,
        r"\dp" => query(client, include_str!("sql/privileges.sql"), both)?,
        r"\ddp" => {
            let filter = (!cmd.pattern.is_empty()).then(|| format!("^({})$", cmd.pattern));
            query(
                client,
                r#"SELECT pg_catalog.pg_get_userbyid(d.defaclrole) AS "Owner", n.nspname AS "Schema",
                CASE d.defaclobjtype WHEN 'r' THEN 'table' WHEN 'S' THEN 'sequence' WHEN 'f' THEN 'function'
                WHEN 'T' THEN 'type' WHEN 'n' THEN 'schema' END AS "Type",
                pg_catalog.array_to_string(d.defaclacl,E'\n') AS "Access privileges"
                FROM pg_catalog.pg_default_acl d LEFT JOIN pg_catalog.pg_namespace n ON n.oid=d.defaclnamespace
                WHERE $1::text IS NULL OR n.nspname ~ $1 OR pg_catalog.pg_get_userbyid(d.defaclrole) ~ $1
                ORDER BY 1,2,3"#,
                &[&filter],
            )?
        }
        r"\df" => query(
            client,
            &format!(
                r#"SELECT n.nspname AS "Schema",p.proname AS "Name",
            pg_catalog.pg_get_function_result(p.oid) AS "Result data type",
            pg_catalog.pg_get_function_arguments(p.oid) AS "Argument data types",
            CASE WHEN COALESCE(to_jsonb(p)->>'prokind',CASE WHEN (to_jsonb(p)->>'proisagg')::boolean THEN 'a'
                WHEN (to_jsonb(p)->>'proiswindow')::boolean THEN 'w' END)='a' THEN 'agg'
                WHEN COALESCE(to_jsonb(p)->>'prokind',CASE WHEN (to_jsonb(p)->>'proiswindow')::boolean THEN 'w' END)='w' THEN 'window'
                WHEN p.prorettype='pg_catalog.trigger'::pg_catalog.regtype THEN 'trigger' ELSE 'normal' END AS "Type" {}
            FROM pg_catalog.pg_proc p JOIN pg_catalog.pg_namespace n ON n.oid=p.pronamespace
            LEFT JOIN pg_catalog.pg_language l ON l.oid=p.prolang
            WHERE (CASE WHEN $1::text IS NULL THEN pg_catalog.pg_function_is_visible(p.oid) ELSE n.nspname ~ $1 END)
            AND ($2::text IS NULL OR p.proname ~ $2)
            AND ($1 IS NOT NULL OR $2 IS NOT NULL OR n.nspname NOT IN ('pg_catalog','information_schema')) ORDER BY 1,2,4"#,
                extra(
                    r#",CASE p.provolatile WHEN 'i' THEN 'immutable' WHEN 's' THEN 'stable' WHEN 'v' THEN 'volatile' END AS "Volatility",
                pg_catalog.pg_get_userbyid(p.proowner) AS "Owner",l.lanname AS "Language",p.prosrc AS "Source code",
                pg_catalog.obj_description(p.oid,'pg_proc') AS "Description""#
                )
            ),
            both,
        )?,
        r"\dT" => query(
            client,
            &format!(
                include_str!("sql/types.sql"),
                extra(
                    r#"t.typname AS "Internal name",
            CASE WHEN t.typrelid<>0 THEN 'tuple' WHEN t.typlen<0 THEN 'var' ELSE t.typlen::text END AS "Size",
            pg_catalog.array_to_string(ARRAY(SELECT e.enumlabel FROM pg_catalog.pg_enum e WHERE e.enumtypid=t.oid
              ORDER BY e.enumsortorder), E'\n') AS "Elements",pg_catalog.array_to_string(t.typacl, E'\n') AS "Access privileges","#
                )
            ),
            both,
        )?,
        r"\dD" => query(
            client,
            &format!(
                include_str!("sql/domains.sql"),
                extra(
                    r#",pg_catalog.array_to_string(t.typacl, E'\n') AS "Access privileges",
             pg_catalog.obj_description(t.oid,'pg_type') AS "Description""#
                )
            ),
            both,
        )?,
        r"\dx" if cmd.verbose => return extension_details(client, cmd).map(Some),
        r"\dx" => query(
            client,
            r#"SELECT e.extname AS "Name",e.extversion AS "Version",n.nspname AS "Schema",
            pg_catalog.obj_description(e.oid,'pg_extension') AS "Description" FROM pg_catalog.pg_extension e
            LEFT JOIN pg_catalog.pg_namespace n ON n.oid=e.extnamespace WHERE $1::text IS NULL OR e.extname ~ $1 ORDER BY 1,2"#,
            one,
        )?,
        r"\dF" if cmd.verbose => return config_details(client, cmd, &name).map(Some),
        r"\dF" => query(
            client,
            r#"SELECT n.nspname AS "Schema",c.cfgname AS "Name",
            pg_catalog.obj_description(c.oid,'pg_ts_config') AS "Description" FROM pg_catalog.pg_ts_config c
            LEFT JOIN pg_catalog.pg_namespace n ON n.oid=c.cfgnamespace WHERE $1::text IS NULL OR c.cfgname ~ $1 ORDER BY 1,2"#,
            one,
        )?,
        r"\sf" => function_source(client, cmd)?,
        _ => return Ok(None),
    };
    Ok(Some(vec![out]))
}

fn function_source(client: &mut Client, cmd: &Command) -> Result<Output, String> {
    let ty = if cmd.pattern.contains('(') {
        "regprocedure"
    } else {
        "regproc"
    };
    let sql = format!(
        r#"SELECT pg_catalog.pg_get_functiondef($1::text::pg_catalog.{ty}::oid) AS "Source""#
    );
    let mut out = query(client, &sql, &[&cmd.pattern])?;
    out.status.clear();
    if cmd.verbose
        && let Some(Some(source)) = out.rows.first_mut().and_then(|r| r.first_mut())
    {
        let mut n = 0;
        let mut output = String::new();
        for line in source.lines() {
            if n != 0 || line.starts_with("AS ") {
                n += 1;
            }
            let index = if n == 0 { String::new() } else { n.to_string() };
            output.push_str(&format!("{index:<7} {line}\n"));
        }
        *source = output;
    }
    Ok(out)
}

fn extension_details(client: &mut Client, cmd: &Command) -> Result<Vec<Output>, String> {
    // Fetch all matching objects in one round trip, including extensions
    // which currently have no member objects.
    let (_, pattern) = patterns(&cmd.pattern);
    let rows = client.query(
        "SELECT e.extname, pg_catalog.pg_describe_object(d.classid, d.objid, d.objsubid)
         FROM pg_catalog.pg_extension e
         LEFT JOIN pg_catalog.pg_depend d ON d.refclassid='pg_catalog.pg_extension'::pg_catalog.regclass
           AND d.refobjid=e.oid AND d.deptype='e'
         WHERE $1::text IS NULL OR e.extname ~ $1
         ORDER BY 1, 2",
        &[&pattern],
    ).map_err(db_error)?;
    if rows.is_empty() {
        return Ok(vec![Output::message(format!(
            "Did not find any extension named \"{}\".",
            cmd.pattern
        ))]);
    }
    let mut outputs = Vec::new();
    let mut current = None;
    for row in &rows {
        let name: &str = row.try_get(0).map_err(db_error)?;
        if current != Some(name) {
            outputs.push(Output {
                title: format!("\nObjects in extension \"{name}\""),
                headers: vec!["Object description".into()],
                ..Output::default()
            });
            current = Some(name);
        }
        if let Some(description) = row.try_get::<_, Option<String>>(1).map_err(db_error)? {
            outputs
                .last_mut()
                .unwrap()
                .rows
                .push(vec![Some(description)]);
        }
    }
    for output in &mut outputs {
        output.status = format!("SELECT {}", output.rows.len());
    }
    Ok(outputs)
}

fn config_details(
    client: &mut Client,
    cmd: &Command,
    filter: &Option<String>,
) -> Result<Vec<Output>, String> {
    let configs = client.query("SELECT c.oid,c.cfgname,n.nspname,p.prsname,np.nspname
        FROM pg_catalog.pg_ts_config c JOIN pg_catalog.pg_namespace n ON n.oid=c.cfgnamespace
        JOIN pg_catalog.pg_ts_parser p ON c.cfgparser=p.oid JOIN pg_catalog.pg_namespace np ON np.oid=p.prsnamespace
        WHERE $1::text IS NULL OR c.cfgname ~ $1 ORDER BY 1,2", &[filter]).map_err(db_error)?;
    if configs.is_empty() {
        return Ok(vec![Output::message(format!(
            "Did not find any results for pattern \"{}\".",
            cmd.pattern
        ))]);
    }
    configs.into_iter().map(|row|{
        let oid:u32=row.try_get(0).map_err(db_error)?;
        let get = |index:usize| row.try_get::<_,&str>(index).map_err(db_error);
        let mut out = query(client,r#"SELECT t.alias AS "Token",
              btrim(array_agg(m.mapdict::regdictionary ORDER BY m.mapseqno)::text,'{}') AS "Dictionaries"
            FROM pg_catalog.pg_ts_config c JOIN pg_catalog.pg_ts_config_map m ON m.mapcfg=c.oid
            JOIN LATERAL pg_catalog.ts_token_type(c.cfgparser) t ON t.tokid=m.maptokentype
            WHERE c.oid=$1 GROUP BY t.alias ORDER BY 1"#,&[&oid])?;
        out.title=format!("\nText search configuration \"{}.{}\"\nParser: \"{}.{}\"",get(2)?,get(1)?,get(4)?,get(3)?);
        Ok(out)
    }).collect()
}

#[cfg(test)]
mod tests {
    use super::patterns;
    #[test]
    fn case_and_quoting_in_patterns() {
        assert_eq!(
            patterns(r#"foo*."b""$ar*""#),
            (Some("^(foo.*)$".into()), Some(r#"^(b"\$ar\*)$"#.into()))
        );
        assert_eq!(
            patterns("A?B.*"),
            (Some("^(a.b)$".into()), Some("^(.*)$".into()))
        );
        assert_eq!(patterns(""), (None, None));
    }
}
