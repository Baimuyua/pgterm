//! Opt-in generation of the identifier casing file from stored SQL functions.
use crate::Settings;
use postgres::Client;
use std::{
    error::Error,
    fs::OpenOptions,
    io::{self, Write},
    path::Path,
};

// The server ranks source words and returns only matching identifiers. Function
// bodies never leave PostgreSQL and are not written to the casing file.
const CASING: &str = r"
WITH words AS (
    SELECT pg_catalog.regexp_split_to_table(p.prosrc, '\W+') AS word, count(*) AS occurrences
    FROM pg_catalog.pg_proc p
    JOIN pg_catalog.pg_namespace n ON n.oid=p.pronamespace
    JOIN pg_catalog.pg_language l ON l.oid=p.prolang
    WHERE l.lanname IN ('sql','plpgsql')
      AND n.nspname NOT IN ('pg_catalog','information_schema')
    GROUP BY word
), ranked AS (
    SELECT word, row_number() OVER (PARTITION BY lower(word) ORDER BY occurrences DESC) AS precedence
    FROM words WHERE word ~* '[a-z]'
), names AS (
    SELECT attname AS name FROM pg_catalog.pg_attribute
    UNION SELECT relname FROM pg_catalog.pg_class
    UNION SELECT proname FROM pg_catalog.pg_proc
    UNION SELECT typname FROM pg_catalog.pg_type
    UNION SELECT nspname FROM pg_catalog.pg_namespace
    UNION SELECT pg_catalog.unnest(proargnames) FROM pg_catalog.pg_proc
)
SELECT word FROM ranked WHERE lower(word) IN (SELECT name FROM names) AND precedence=1";

impl Settings {
    /// Read an existing file or create one. Never replace user edits.
    pub fn generate_casing_file(
        &mut self,
        client: &mut Client,
        path: &Path,
    ) -> Result<(), Box<dyn Error>> {
        if !path.try_exists()? {
            let words = client
                .query(CASING, &[])?
                .iter()
                .map(|r| r.try_get::<_, String>(0))
                .collect::<Result<Vec<_>, _>>()?;
            match OpenOptions::new().write(true).create_new(true).open(path) {
                Ok(mut file) => file.write_all(words.join("\n").as_bytes())?,
                Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {}
                Err(err) => return Err(err.into()),
            }
        }
        Ok(self.load_casing(path)?)
    }
}
