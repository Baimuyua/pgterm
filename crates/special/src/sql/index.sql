SELECT CASE WHEN i.indisprimary THEN 'primary key, ' WHEN i.indisunique THEN 'unique, ' ELSE '' END
    || a.amname || ', for table "' || n.nspname || '.' || t.relname || '"'
    || COALESCE(', predicate (' || pg_catalog.pg_get_expr(i.indpred,i.indrelid,true) || ')','')
    || CASE WHEN i.indisclustered THEN ', clustered' ELSE '' END
    || CASE WHEN NOT i.indisvalid THEN ', invalid' ELSE '' END
    || CASE WHEN NOT i.indimmediate AND con.condeferrable THEN ', deferrable' ELSE '' END
    || CASE WHEN NOT i.indimmediate AND con.condeferred THEN ', initially deferred' ELSE '' END
FROM pg_catalog.pg_index i
JOIN pg_catalog.pg_class c ON c.oid=i.indexrelid
JOIN pg_catalog.pg_namespace n ON c.relnamespace=n.oid
JOIN pg_catalog.pg_am a ON a.oid=c.relam
JOIN pg_catalog.pg_class t ON t.oid=i.indrelid
LEFT JOIN pg_catalog.pg_constraint con ON con.conrelid=i.indrelid AND con.conindid=i.indexrelid AND con.contype IN ('p','u','x')
WHERE i.indexrelid=$1
