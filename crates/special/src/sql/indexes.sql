SELECT '    "' || c.relname || '" ' ||
    CASE WHEN con.contype='x' THEN pg_catalog.pg_get_constraintdef(con.oid,true) ELSE
       CASE WHEN i.indisprimary THEN 'PRIMARY KEY, '
            WHEN i.indisunique AND con.contype='u' THEN 'UNIQUE CONSTRAINT, '
            WHEN i.indisunique THEN 'UNIQUE, ' ELSE '' END
       || pg_catalog.regexp_replace(pg_catalog.pg_get_indexdef(i.indexrelid,0,true), '^.*? USING ', '')
       || CASE WHEN con.condeferrable THEN ' DEFERRABLE' ELSE '' END
       || CASE WHEN con.condeferred THEN ' INITIALLY DEFERRED' ELSE '' END
    END
    || CASE WHEN i.indisclustered THEN ' CLUSTER' ELSE '' END
    || CASE WHEN NOT i.indisvalid THEN ' INVALID' ELSE '' END
FROM pg_catalog.pg_index i
JOIN pg_catalog.pg_class c ON i.indexrelid=c.oid
LEFT JOIN pg_catalog.pg_constraint con ON con.conrelid=i.indrelid AND con.conindid=i.indexrelid AND con.contype IN ('p','u','x')
WHERE i.indrelid=$1
ORDER BY i.indisprimary DESC,i.indisunique DESC,c.relname
