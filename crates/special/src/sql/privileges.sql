SELECT n.nspname AS "Schema", c.relname AS "Name",
       CASE c.relkind WHEN 'r' THEN 'table' WHEN 'v' THEN 'view'
           WHEN 'm' THEN 'materialized view' WHEN 'S' THEN 'sequence'
           WHEN 'f' THEN 'foreign table' WHEN 'p' THEN 'partitioned table' END AS "Type",
       pg_catalog.array_to_string(c.relacl, E'\n') AS "Access privileges",
       pg_catalog.array_to_string(ARRAY(
           SELECT attname || E':\n  ' || pg_catalog.array_to_string(attacl, E'\n  ')
           FROM pg_catalog.pg_attribute a
           WHERE attrelid=c.oid AND NOT attisdropped AND attacl IS NOT NULL
       ), E'\n') AS "Column privileges",
       pg_catalog.array_to_string(ARRAY(
           SELECT polname
               || CASE WHEN NOT polpermissive THEN ' (RESTRICTIVE)' ELSE '' END
               || CASE WHEN polcmd != '*' THEN ' (' || polcmd::text || '):' ELSE ':' END
               || COALESCE(E'\n  (u): ' || pg_catalog.pg_get_expr(polqual,polrelid),'')
               || COALESCE(E'\n  (c): ' || pg_catalog.pg_get_expr(polwithcheck,polrelid),'')
               || CASE WHEN polroles <> '{0}' THEN E'\n  to: ' || pg_catalog.array_to_string(
                    ARRAY(SELECT rolname FROM pg_catalog.pg_roles WHERE oid=ANY(polroles) ORDER BY 1),', ')
                  ELSE '' END
           FROM pg_catalog.pg_policy pol WHERE polrelid=c.oid
       ), E'\n') AS "Policies"
FROM pg_catalog.pg_class c
LEFT JOIN pg_catalog.pg_namespace n ON n.oid=c.relnamespace
WHERE c.relkind IN ('r','v','m','S','f','p') AND n.nspname !~ '^pg_'
  AND ($1::text IS NULL OR n.nspname ~ $1)
  AND ($2::text IS NULL OR c.relname ~ $2)
  AND ($1 IS NOT NULL OR $2 IS NOT NULL OR pg_catalog.pg_table_is_visible(c.oid))
ORDER BY 1,2
