//! Load a catalog on the caller's connection. No database access happens while typing.
use pgterm_sql_analysis::meta::{ColumnMetadata, ForeignKey, FunctionMetadata, FunctionRow};
use postgres::{Client, Error};
use serde::Deserialize;

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Catalog {
    pub search_path: Vec<String>,
    pub databases: Vec<String>,
    pub schemas: Vec<String>,
    pub relations: Vec<Relation>,
    pub functions: Vec<FunctionMetadata>,
    pub datatypes: Vec<(String, String)>,
    pub foreignkeys: Vec<ForeignKey>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct Relation {
    pub schema: String,
    pub name: String,
    #[serde(default)]
    pub view: bool,
    pub columns: Vec<ColumnMetadata>,
}

const RELATIONS: &str = "
 SELECT n.nspname, c.relname, c.relkind IN ('v','m'),
        a.attname, a.atttypid::pg_catalog.regtype::text, a.atthasdef,
        pg_catalog.pg_get_expr(d.adbin,d.adrelid,true)
 FROM pg_catalog.pg_class c
 JOIN pg_catalog.pg_namespace n ON n.oid=c.relnamespace
 LEFT JOIN pg_catalog.pg_attribute a ON a.attrelid=c.oid AND a.attnum>0 AND NOT a.attisdropped
 LEFT JOIN pg_catalog.pg_attrdef d ON d.adrelid=c.oid AND d.adnum=a.attnum
 WHERE c.relkind IN ('r','p','f','v','m')
 ORDER BY n.nspname,c.relname,a.attnum";

const FOREIGN_KEYS: &str = "
 SELECT pn.nspname, p.relname, pa.attname, cn.nspname, c.relname, ca.attname
 FROM pg_catalog.pg_constraint f
 JOIN pg_catalog.pg_class p ON p.oid=f.confrelid
 JOIN pg_catalog.pg_namespace pn ON pn.oid=p.relnamespace
 JOIN pg_catalog.pg_class c ON c.oid=f.conrelid
 JOIN pg_catalog.pg_namespace cn ON cn.oid=c.relnamespace
 CROSS JOIN LATERAL pg_catalog.generate_subscripts(f.conkey,1) AS j(i)
 JOIN pg_catalog.pg_attribute pa ON pa.attrelid=p.oid AND pa.attnum=f.confkey[j.i]
 JOIN pg_catalog.pg_attribute ca ON ca.attrelid=c.oid AND ca.attnum=f.conkey[j.i]
 WHERE f.contype='f' ORDER BY f.oid,j.i";

const DATATYPES: &str = "
 SELECT n.nspname,t.typname FROM pg_catalog.pg_type t
 JOIN pg_catalog.pg_namespace n ON n.oid=t.typnamespace
 LEFT JOIN pg_catalog.pg_class c ON c.oid=t.typrelid
 WHERE (t.typrelid=0 OR c.relkind='c')
 AND NOT EXISTS (SELECT FROM pg_catalog.pg_type e WHERE e.oid=t.typelem AND e.typarray=t.oid)
 AND n.nspname NOT IN ('pg_catalog','information_schema') ORDER BY 1,2";

const FUNCTIONS: &str = "
 SELECT n.nspname,p.proname,p.proargnames,
        COALESCE(p.proallargtypes::pg_catalog.regtype[],p.proargtypes::pg_catalog.regtype[])::text[],
        p.proargmodes::text[],p.prorettype::pg_catalog.regtype::text,
        p.prokind='a',p.prokind='w',p.proretset,
        EXISTS(SELECT FROM pg_catalog.pg_depend d WHERE d.objid=p.oid
               AND d.classid='pg_catalog.pg_proc'::pg_catalog.regclass AND d.deptype='e'),
        pg_catalog.pg_get_expr(p.proargdefaults,0)
 FROM pg_catalog.pg_proc p JOIN pg_catalog.pg_namespace n ON n.oid=p.pronamespace
 WHERE p.prorettype <> 'pg_catalog.trigger'::pg_catalog.regtype ORDER BY 1,2";

fn names(client: &mut Client, sql: &str) -> Result<Vec<String>, Error> {
    client
        .query(sql, &[])?
        .iter()
        .map(|row| row.try_get(0))
        .collect()
}

impl Catalog {
    /// Capture the foreground session's effective search path when catalog
    /// contents are loaded on a separate connection.
    pub fn current_search_path(client: &mut Client) -> Result<Vec<String>, Error> {
        names(
            client,
            "SELECT pg_catalog.unnest(pg_catalog.current_schemas(true))",
        )
    }

    pub fn load(client: &mut Client) -> Result<Self, Error> {
        let mut catalog = Self {
            search_path: Self::current_search_path(client)?,
            schemas: names(
                client,
                "SELECT nspname FROM pg_catalog.pg_namespace ORDER BY 1",
            )?,
            databases: names(
                client,
                "SELECT datname FROM pg_catalog.pg_database ORDER BY 1",
            )?,
            ..Self::default()
        };
        for row in client.query(RELATIONS, &[])? {
            let schema: &str = row.try_get(0)?;
            let name: &str = row.try_get(1)?;
            if catalog
                .relations
                .last()
                .is_none_or(|t| t.schema != schema || t.name != name)
            {
                catalog.relations.push(Relation {
                    schema: schema.into(),
                    name: name.into(),
                    view: row.try_get(2)?,
                    columns: Vec::new(),
                });
            }
            if let Some(column) = row.try_get::<_, Option<String>>(3)? {
                catalog
                    .relations
                    .last_mut()
                    .unwrap()
                    .columns
                    .push(ColumnMetadata {
                        name: column,
                        datatype: row.try_get(4)?,
                        has_default: row.try_get(5)?,
                        default: row.try_get(6)?,
                        ..Default::default()
                    });
            }
        }
        for row in client.query(FOREIGN_KEYS, &[])? {
            catalog.foreignkeys.push(ForeignKey {
                parentschema: row.try_get(0)?,
                parenttable: row.try_get(1)?,
                parentcolumn: row.try_get(2)?,
                childschema: row.try_get(3)?,
                childtable: row.try_get(4)?,
                childcolumn: row.try_get(5)?,
            });
        }
        let version: i32 = client
            .query_one(
                "SELECT pg_catalog.current_setting('server_version_num')::int",
                &[],
            )?
            .try_get(0)?;
        let sql = if version < 110000 {
            FUNCTIONS.replace("p.prokind='a',p.prokind='w'", "p.proisagg,p.proiswindow")
        } else {
            FUNCTIONS.to_owned()
        };
        for row in client.query(&sql, &[])? {
            catalog.functions.push(
                FunctionRow {
                    schema_name: row.try_get(0)?,
                    func_name: row.try_get(1)?,
                    arg_names: row.try_get(2)?,
                    arg_types: row.try_get(3)?,
                    arg_modes: row.try_get(4)?,
                    return_type: row.try_get(5)?,
                    is_aggregate: row.try_get(6)?,
                    is_window: row.try_get(7)?,
                    is_set_returning: row.try_get(8)?,
                    is_extension: row.try_get(9)?,
                    arg_defaults: row.try_get(10)?,
                }
                .into(),
            );
        }
        for row in client.query(DATATYPES, &[])? {
            catalog.datatypes.push((row.try_get(0)?, row.try_get(1)?));
        }
        Ok(catalog)
    }
}
