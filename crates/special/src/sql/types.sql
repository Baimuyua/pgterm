SELECT n.nspname AS "Schema", pg_catalog.format_type(t.oid,NULL) AS "Name",
       {} pg_catalog.obj_description(t.oid,'pg_type') AS "Description"
FROM pg_catalog.pg_type t
LEFT JOIN pg_catalog.pg_namespace n ON n.oid=t.typnamespace
WHERE (t.typrelid=0 OR (SELECT c.relkind='c' FROM pg_catalog.pg_class c WHERE c.oid=t.typrelid))
  AND NOT EXISTS(SELECT 1 FROM pg_catalog.pg_type el WHERE el.oid=t.typelem AND el.typarray=t.oid)
  AND (CASE WHEN $1::text IS NULL THEN pg_catalog.pg_type_is_visible(t.oid) ELSE n.nspname ~ $1 END)
  AND ($2::text IS NULL OR t.typname ~ $2 OR pg_catalog.format_type(t.oid,NULL) ~ $2)
  AND ($1 IS NOT NULL OR $2 IS NOT NULL OR n.nspname NOT IN ('pg_catalog','information_schema'))
ORDER BY 1,2
