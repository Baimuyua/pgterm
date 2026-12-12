//! Operator names contain regular-expression metacharacters. Interpret them
//! literally, apart from unquoted glob wildcards in catalog patterns.
use crate::{Command, Output, catalog};
use postgres::Client;

pub(crate) fn list(client: &mut Client, cmd: &Command) -> Result<Output, String> {
    let (schema, name) = catalog::split_patterns(&cmd.pattern, true);
    let system = cmd.name == r"\doS" || !cmd.pattern.is_empty();
    let function = if cmd.verbose {
        r#", o.oprcode::pg_catalog.regproc::text AS "Function""#
    } else {
        ""
    };
    let sql = format!(
        r#"SELECT n.nspname AS "Schema", o.oprname AS "Name",
        pg_catalog.format_type(NULLIF(o.oprleft,0), NULL) AS "Left arg type",
        pg_catalog.format_type(NULLIF(o.oprright,0), NULL) AS "Right arg type",
        pg_catalog.format_type(o.oprresult, NULL) AS "Result type"{function},
        COALESCE(pg_catalog.obj_description(o.oid,'pg_operator'),
                 pg_catalog.obj_description(o.oprcode,'pg_proc')) AS "Description"
        FROM pg_catalog.pg_operator o
        JOIN pg_catalog.pg_namespace n ON n.oid=o.oprnamespace
        WHERE (CASE WHEN $1::text IS NULL THEN pg_catalog.pg_operator_is_visible(o.oid)
                    ELSE n.nspname ~ $1 END)
          AND ($2::text IS NULL OR o.oprname ~ $2)
          AND ($3 OR n.nspname NOT IN ('pg_catalog','information_schema'))
        ORDER BY 1,2,3,4"#
    );
    catalog::query(client, &sql, &[&schema, &name, &system])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn operator_punctuation_and_globs_are_distinct() {
        for (input, expected) in [
            ("+", r"^(\+)$"),
            ("||", r"^(\|\|)$"),
            ("*", "^(.*)$"),
            (r#""*""#, r"^(\*)$"),
            (r#""?""#, r"^(\?)$"),
        ] {
            assert_eq!(
                catalog::split_patterns(input, true).1.as_deref(),
                Some(expected)
            );
        }
    }
}
