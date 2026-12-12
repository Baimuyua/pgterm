SELECT n.nspname AS "Schema", t.typname AS "Name",
       pg_catalog.format_type(t.typbasetype, t.typtypmod) AS "Type",
       pg_catalog.ltrim(COALESCE((SELECT ' collate ' || c.collname
           FROM pg_catalog.pg_collation c, pg_catalog.pg_type bt
           WHERE c.oid=t.typcollation AND bt.oid=t.typbasetype AND t.typcollation<>bt.typcollation),'')
           || CASE WHEN t.typnotnull THEN ' not null' ELSE '' END
           || COALESCE(' default ' || t.typdefault,'')) AS "Modifier",
       pg_catalog.array_to_string(ARRAY(SELECT pg_catalog.pg_get_constraintdef(r.oid, TRUE)
           FROM pg_catalog.pg_constraint r WHERE t.oid=r.contypid), ' ') AS "Check" {}
FROM pg_catalog.pg_type t
LEFT JOIN pg_catalog.pg_namespace n ON n.oid=t.typnamespace
WHERE t.typtype='d'
  AND CASE WHEN $1::text IS NULL AND $2::text IS NULL
           THEN n.nspname NOT IN ('pg_catalog','information_schema') AND pg_catalog.pg_type_is_visible(t.oid)
           ELSE ($1 IS NULL OR n.nspname ~ $1) AND ($2 IS NULL OR t.typname ~ $2) END
ORDER BY 1,2
