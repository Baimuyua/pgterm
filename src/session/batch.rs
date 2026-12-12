//! SQL, file and meta-command dispatch in the active database session.
use super::{Flow, Level, Session, confirm};
use crate::execution;
use pgterm_terminal::Transaction;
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
            return Err("Too many nested pgterm commands.".into());
        }
        if interactive && let Some(query) = execution::editor_suffix(input) {
            return self.edit_buffer(query);
        }
        let statements = execution::commands(input);
        // Ask once before the first statement of an interactive SQL block.
        // File inputs and nested metacommands keep independent guards.
        let preflight = interactive
            && statements.len() > 1
            && statements
                .iter()
                .all(|s| !execution::strip_leading_comments(s).starts_with('\\'))
            && statements.iter().any(|s| self.warnings.is_destructive(s));
        if preflight && !self.authorize(input)? {
            return Ok(Flow::Stop);
        }
        let resume = self.config.main("on_error").eq_ignore_ascii_case("RESUME");
        for sql in statements {
            let force = self.force;
            self.force |= preflight;
            let result = self.command(sql, interactive, nesting);
            self.force = force;
            match result? {
                Flow::Continue => (),
                Flow::Stop if resume => (),
                other => return Ok(other),
            }
        }
        Ok(Flow::Continue)
    }

    fn command(&mut self, sql: &str, interactive: bool, nesting: usize) -> Result<Flow, String> {
        if let Some((outer, seconds)) = pgterm_special::watch(sql) {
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
                let flow = self.single(&query, interactive, nesting)?;
                if flow != Flow::Continue || self.cancel.interrupted() {
                    return Ok(flow);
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
        if !matches!(flow, Flow::Edit(_)) {
            self.previous = Some(sql.to_owned());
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
        #[cfg(feature = "embedded")]
        if self.capture_result && !matches!(text, r"\q" | "quit" | "exit" | ":q") {
            self.return_table = None;
        }
        self.cancel.clear();
        let (sql, vertical) = execution::vertical_suffix(text);
        if let Some(cmd) = pgterm_special::parse(sql) {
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

    fn authorize(&mut self, sql: &str) -> Result<bool, String> {
        if self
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
            return Ok(false);
        }
        if !self.force && io::stdin().is_terminal() {
            let alias = &self.info.dsn_alias;
            let suffix = if alias.is_empty() {
                String::new()
            } else {
                format!(" in {alias}")
            };
            if !confirm(&format!(
                "You're about to run a destructive command{suffix}.\nDo you want to proceed?"
            )) {
                self.emit(sql, "Wise choice!", false)?;
                self.cancel_message()?;
                return Ok(false);
            }
            self.emit(sql, "Your call!", false)?;
        }
        Ok(true)
    }

    pub(super) fn run_sql(
        &mut self,
        sql: &str,
        vertical: bool,
        interactive: bool,
    ) -> Result<Flow, String> {
        let sql = sql.trim_end_matches(';').trim_end();
        if self.warnings.is_destructive(sql) && !self.authorize(sql)? {
            return Ok(Flow::Stop);
        }
        let started = Instant::now();
        let statement = if self.explain {
            Cow::Owned(format!(
                "EXPLAIN (ANALYZE, COSTS, VERBOSE, BUFFERS, FORMAT JSON) {sql}"
            ))
        } else {
            Cow::Borrowed(sql)
        };
        let cap = execution::select_limit(&statement, self.row_limit);
        let mut retried = false;
        let results = loop {
            let prior = self.info.transaction;
            let closed_before = self.conn.client.is_closed();
            let outcome = self.with_cancel(|session| {
                execution::query_limited(
                    &mut session.conn.client,
                    &statement,
                    &mut session.info.transaction,
                    cap,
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
            match outcome {
                Ok(results) => break results,
                Err(_) if self.cancel.interrupted() => {
                    self.cancel_message()?;
                    return Ok(Flow::Stop);
                }
                Err(e) => {
                    self.diagnostics.record(
                        Level::Error,
                        format_args!(
                            "Query failed. SQLSTATE {}",
                            e.code().map_or("unknown", |c| c.code())
                        ),
                    );
                    if !self.tuples {
                        // A server message can include fragments of the original query or
                        // its arguments, even without the LINE and CONTEXT annotations.
                        let message = if self.hide_sql {
                            format!(
                                "Named query failed. SQLSTATE {}",
                                e.code().map_or("unknown", |c| c.code())
                            )
                        } else {
                            execution::render_error(&e, &statement, self.settings.verbose_errors)
                        };
                        self.emit(sql, &message, false)?;
                    }
                    let disconnected = self.conn.client.is_closed()
                        || e.is_closed()
                        || e.as_db_error().is_some_and(|d| {
                            matches!(
                                d.parsed_severity(),
                                Some(
                                    postgres::error::Severity::Fatal
                                        | postgres::error::Severity::Panic
                                )
                            )
                        });
                    if disconnected {
                        if retried {
                            return Ok(Flow::AbortBatch);
                        }
                        retried = true;
                        println!("Reconnecting...");
                        let connection = self
                            .conn
                            .reconnect()
                            .map_err(|e| format!("Reconnect Failed: {e}"))?;
                        self.replace_connection(connection);
                        println!("Reconnected!");
                        // The server may already have committed a write. Never blindly
                        // repeat it or continue a lost transaction in a fresh session.
                        if prior != Transaction::Idle {
                            eprintln!("Transaction lost. Skipping the rest of this batch.");
                            return Ok(Flow::AbortBatch);
                        }
                        let replayable = closed_before || execution::retryable(&statement);
                        let retry = replayable
                            && self.config.boolean("auto_retry_closed_connection")
                            || interactive && confirm("Run the query from before reconnecting?");
                        if retry {
                            println!("Running query...");
                            continue;
                        }
                        return Ok(Flow::AbortBatch);
                    }
                    return Ok(Flow::Stop);
                }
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
            if let Some(limit) = cap
                && table
                    .status
                    .strip_prefix("SELECT ")
                    .and_then(|n| n.parse::<usize>().ok())
                    .is_some_and(|n| n > limit)
            {
                println!("The result was limited to {limit} rows");
                table.status = format!("SELECT {limit}");
            }
            if self.config.boolean("case_column_headers") {
                for column in &mut table.headers {
                    *column = self.complete.case(column);
                }
            }
            self.emit_table(sql, &table, vertical)?;
            #[cfg(feature = "embedded")]
            if self.capture_result
                && !self.explain
                && !self.hide_sql
                && !table.headers.is_empty()
                && (table.status.starts_with("SELECT ") || table.status == "SHOW")
            {
                // Transfer the actual rows. Replaying a SELECT can repeat side effects.
                self.return_table = Some(table);
            }
        }
        self.diagnostics.record(
            Level::Debug,
            format_args!("Query finished in {} us", started.elapsed().as_micros()),
        );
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
