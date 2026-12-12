//! SQL, file and meta-command dispatch in the active database session.
use super::{Flow, Session, confirm};
use crate::execution;
use pgcli_terminal::Transaction;
use postgres::fallible_iterator::FallibleIterator;
use std::{
    borrow::Cow,
    io::{self, IsTerminal},
    thread,
    time::{Duration, Instant},
};

impl Session {
    pub(super) fn batch(
        &mut self,
        input: &str,
        interactive: bool,
        nesting: usize,
    ) -> Result<Flow, String> {
        if nesting > 32 {
            return Err("Too many nested pgcli commands.".into());
        }
        let mut flow = Flow::Continue;
        for sql in execution::commands(input) {
            flow = self.command(sql, interactive, nesting)?;
            if flow == Flow::Quit
                || (flow == Flow::Stop && self.config.main("on_error") != "RESUME")
            {
                return Ok(flow);
            }
        }
        Ok(flow)
    }

    fn command(&mut self, sql: &str, interactive: bool, nesting: usize) -> Result<Flow, String> {
        if let Some((outer, seconds)) = pgcli_special::watch(sql) {
            let query = if outer.trim().is_empty() {
                match self.previous.as_ref() {
                    Some(query) => query.clone(),
                    None => {
                        self.emit(sql, "\\watch cannot be used with an empty query", false)?;
                        return Ok(Flow::Stop);
                    }
                }
            } else {
                outer.trim().to_owned()
            };
            loop {
                if self.single(&query, interactive, nesting)? != Flow::Continue
                    || self.cancel.interrupted()
                {
                    break;
                }
                println!("Waiting for {seconds} seconds before repeating");
                let deadline = Instant::now() + Duration::from_secs(seconds);
                while Instant::now() < deadline && !self.cancel.interrupted() {
                    thread::sleep(
                        Duration::from_millis(50)
                            .min(deadline.saturating_duration_since(Instant::now())),
                    );
                }
                if self.cancel.interrupted() {
                    break;
                }
            }
            return Ok(Flow::Continue);
        }
        let flow = self.single(sql, interactive, nesting)?;
        self.previous = Some(sql.to_owned());
        if flow == Flow::Quit {
            self.quit = true;
        }
        Ok(flow)
    }

    pub(super) fn single(
        &mut self,
        text: &str,
        interactive: bool,
        nesting: usize,
    ) -> Result<Flow, String> {
        let text = execution::strip_leading_comments(text).trim();
        if text.is_empty() || text == ";" {
            return Ok(Flow::Continue);
        }
        self.cancel.clear();
        let (sql, vertical) = execution::vertical_suffix(text);
        if let Some(cmd) = pgcli_special::parse(sql) {
            return self.special(sql, &cmd, interactive, nesting);
        }
        if sql.starts_with('\\') {
            self.emit(
                sql,
                &format!(
                    "Command not found: {}",
                    sql.split_whitespace().next().unwrap_or("")
                ),
                false,
            )?;
            return Ok(Flow::Stop);
        }
        self.run_sql(sql, vertical, interactive)
    }

    pub(super) fn run_sql(
        &mut self,
        sql: &str,
        vertical: bool,
        interactive: bool,
    ) -> Result<Flow, String> {
        let sql = sql.trim_end_matches(';').trim_end();
        let dangerous = self.warnings.is_destructive(sql);
        if dangerous
            && self
                .config
                .boolean("destructive_statements_require_transaction")
            && self.info.transaction != Transaction::Active
        {
            self.emit(
                sql,
                "Destructive statements must be run within a transaction.",
                false,
            )?;
            self.cancel_message()?;
            return Ok(Flow::Continue);
        }
        if dangerous && !self.force && io::stdin().is_terminal() {
            let where_ = self.info.dsn_alias.as_str();
            let text = if where_.is_empty() {
                String::new()
            } else {
                format!(" in {where_}")
            };
            if !confirm(&format!(
                "You're about to run a destructive command{text}.\nDo you want to proceed?"
            )) {
                self.emit(sql, "Wise choice!", false)?;
                self.cancel_message()?;
                return Ok(Flow::Continue);
            }
            self.emit(sql, "Your call!", false)?;
        }
        let started = Instant::now();
        let statement = if self.explain {
            Cow::Owned(format!(
                "EXPLAIN (ANALYZE, COSTS, VERBOSE, BUFFERS, FORMAT JSON) {sql}"
            ))
        } else {
            Cow::Borrowed(sql)
        };
        let outcome = self.with_cancel(|session| {
            execution::query(
                &mut session.conn.client,
                &statement,
                &mut session.info.transaction,
            )
        });
        for notice in self.conn.notices() {
            self.emit(sql, &notice, false)?;
        }
        let notifications: Vec<String> = {
            let mut pending = self.conn.client.notifications();
            let mut pending = pending.iter();
            let mut messages = Vec::new();
            while let Ok(Some(message)) = pending.next() {
                messages.push(format!(
                    "Notification received on channel \"{}\" (PID {}):\n{}",
                    message.channel(),
                    message.process_id(),
                    message.payload()
                ));
            }
            messages
        };
        for message in notifications {
            self.emit(sql, &message, false)?;
        }
        let results = match outcome {
            Ok(results) => results,
            Err(_) if self.cancel.interrupted() => {
                self.cancel_message()?;
                return Ok(Flow::Stop);
            }
            Err(e) => {
                if !self.tuples {
                    self.emit(
                        sql,
                        &execution::render_error(&e, &statement, self.settings.verbose_errors),
                        false,
                    )?;
                }
                if self.conn.client.is_closed()
                    && self.config.boolean("auto_retry_closed_connection")
                    && let Ok(connection) = self.conn.reconnect()
                {
                    self.replace_connection(connection);
                    println!("Reconnected to the database.");
                }
                return Ok(Flow::Stop);
            }
        };
        for mut table in results {
            if self.explain
                && !self.tuples
                && let Some(plan) = crate::explain::render(&table)
            {
                self.emit(sql, &plan, false)?;
                continue;
            }
            if interactive
                && self.row_limit > 0
                && table.rows.len() > self.row_limit
                && table.status.starts_with("SELECT ")
                && !confirm(&format!(
                    "The result of your query is {} rows. Do you want to continue?",
                    table.rows.len()
                ))
            {
                continue;
            }
            if self.config.boolean("case_column_headers") {
                for column in &mut table.headers {
                    *column = self.complete.case(column);
                }
            }
            self.emit_table(sql, &table, vertical)?;
        }
        if self.settings.timing && !self.tuples {
            println!("Time: {:.3}s", started.elapsed().as_secs_f64());
        }
        if interactive {
            self.complete.record_query(sql);
            let first = sql
                .split_whitespace()
                .next()
                .unwrap_or("")
                .to_ascii_uppercase();
            if matches!(
                first.as_str(),
                "ALTER" | "CREATE" | "DROP" | "SET" | "RESET" | "COMMIT" | "ROLLBACK"
            ) {
                self.refresh_catalog();
            }
        }
        Ok(Flow::Continue)
    }
}
