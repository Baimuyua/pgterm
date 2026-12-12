//! Session and filesystem actions requested through a pgcli metacommand.
use super::*;
use pgcli_special::{Command as MetaCommand, NamedAction};

impl Session {
    pub(super) fn special(
        &mut self,
        sql: &str,
        cmd: &MetaCommand,
        interactive: bool,
        nesting: usize,
    ) -> Result<Flow, String> {
        if let Some(status) = self.settings.apply(cmd) {
            self.emit(sql, &status, cmd.name != r"\qecho")?;
            return Ok(Flow::Continue);
        }
        let argument = cmd.pattern.as_str();
        let action = match cmd.name {
            r"\q" | "exit" | "quit" | ":q" => return Ok(Flow::Quit),
            r"\c" => {
                self.change_db(argument)?;
                return Ok(Flow::Continue);
            }
            r"\conninfo" => {
                let host = self.conn.host.as_str();
                if host.starts_with('/') {
                    format!(
                        "You are connected to database \"{}\" as user \"{}\" on socket \"{}\" at port \"{}\".",
                        self.conn.database, self.conn.user, host, self.conn.port
                    )
                } else {
                    format!(
                        "You are connected to database \"{}\" as user \"{}\" on host \"{}\" at port \"{}\".",
                        self.conn.database, self.conn.user, host, self.conn.port
                    )
                }
            }
            r"\#" => {
                self.prompt_override = Some(if argument.is_empty() {
                    self.config.main("prompt").into()
                } else {
                    argument.into()
                });
                String::new()
            }
            r"\refresh" => {
                self.refresh_catalog();
                "Auto-completion refresh started in the background.".into()
            }
            r"\i" => {
                if argument.is_empty() {
                    return self.command_error(sql, "\\i: missing required argument");
                }
                let path = config::expand(without_quotes(argument));
                return match fs::read_to_string(path) {
                    Ok(contents) => self.batch(&contents, interactive, nesting + 1),
                    Err(e) => self.command_error(sql, &e.to_string()),
                };
            }
            r"\cd" => {
                let directory = if argument.is_empty() {
                    config::home()
                } else {
                    config::expand(without_quotes(argument))
                };
                if let Err(e) = env::set_current_dir(&directory) {
                    return self.command_error(sql, &e.to_string());
                }
                env::current_dir()
                    .map_err(|e| e.to_string())?
                    .display()
                    .to_string()
            }
            r"\ls" => {
                let path = config::expand(if argument.is_empty() {
                    "."
                } else {
                    without_quotes(argument)
                });
                match list_dir(&path) {
                    Ok(list) => list,
                    Err(e) => return self.command_error(sql, &e.to_string()),
                }
            }
            r"\o" => {
                if argument.is_empty() {
                    self.output_file = None;
                    "Output capture disabled".to_owned()
                } else {
                    let path = config::expand(without_quotes(argument));
                    if let Err(e) = append(&path, "") {
                        return self.command_error(sql, &e);
                    }
                    let path = std::path::absolute(path).map_err(|e| e.to_string())?;
                    let message = format!("Capturing query output to {}.", path.display());
                    self.output_file = Some(path);
                    message
                }
            }
            r"\log-file" => {
                if argument.is_empty() {
                    self.log_file = None;
                    "Logfile capture disabled".to_owned()
                } else {
                    let path = config::expand(without_quotes(argument));
                    if let Err(e) = append(&path, "") {
                        return self.command_error(sql, &e);
                    }
                    let path = std::path::absolute(path).map_err(|e| e.to_string())?;
                    let message = format!("Capturing query output to logfile {}.", path.display());
                    self.log_file = Some(path);
                    message
                }
            }
            r"\!" => {
                if argument.is_empty() {
                    let _ = Command::new(env::var_os("SHELL").unwrap_or_else(|| "/bin/sh".into()))
                        .status();
                } else if let Err(e) = local_program(argument).and_then(|mut child| child.status())
                {
                    return self.command_error(sql, &e.to_string());
                }
                String::new()
            }
            r"\T" => {
                if output::FORMATS.contains(&argument) {
                    self.format = argument.into();
                    format!("Changed table format to {argument}")
                } else {
                    format!(
                        "Table format {argument} not recognized. Allowed formats:\n\t{}\nCurrently set to: {}",
                        output::FORMATS.join("\n\t"),
                        self.format
                    )
                }
            }
            r"\e" | r"\ef" | r"\ev" => {
                let edited = match self.edit_command(cmd) {
                    Ok(result) => result,
                    Err(e) => return self.command_error(sql, &e),
                };
                return if let Some(edited) = edited {
                    self.batch(&edited, interactive, nesting + 1)
                } else {
                    Ok(Flow::Continue)
                };
            }
            r"\n" | r"\np" | r"\ns" | r"\nd" | r"\ne" => {
                match pgcli_special::named(cmd, self.config.section("named queries")) {
                    Ok(NamedAction::Display(out)) => {
                        self.emit_special(sql, out)?;
                        return Ok(Flow::Continue);
                    }
                    Ok(NamedAction::Run { sql: query, title }) => {
                        if !self.settings.quiet && !title.is_empty() {
                            self.emit(sql, &title, false)?;
                        }
                        return self.run_sql(&query, false, interactive);
                    }
                    Ok(NamedAction::Save { name, sql: query }) => {
                        self.save_named(&name, Some(query))?;
                        "Saved.".to_owned()
                    }
                    Ok(NamedAction::Delete(name)) => {
                        if self.config.get("named queries", &name).is_some() {
                            self.save_named(&name, None)?;
                            format!("{name}: Deleted")
                        } else {
                            format!("{name}: Not Found.")
                        }
                    }
                    Ok(NamedAction::Edit(name)) => {
                        let query = self.config.get("named queries", &name).unwrap_or_default();
                        if let Some(new) = edit_text(query, None)? {
                            self.save_named(&name, Some(new))?;
                        }
                        String::new()
                    }
                    Err(error) => return self.command_error(sql, &error),
                }
            }
            r"\g" | r"\G" => {
                let previous = self.previous.clone().unwrap_or_default();
                if previous.is_empty() {
                    return Ok(Flow::Continue);
                }
                let query = if cmd.name == r"\G" {
                    format!("{previous} \\G")
                } else {
                    previous
                };
                return self.batch(&query, interactive, nesting + 1);
            }
            _ => match self
                .with_cancel(|session| pgcli_special::execute(&mut session.conn.client, cmd))
            {
                Ok(Some(outputs)) => {
                    for out in outputs {
                        self.emit_special(sql, out)?;
                    }
                    return Ok(Flow::Continue);
                }
                Ok(None) => {
                    return self.command_error(sql, &format!("Command not found: {}", cmd.name));
                }
                Err(error) if error == "'pattern'" && cmd.name == r"\dx" => {
                    eprintln!("{error}");
                    return Ok(Flow::Stop);
                }
                Err(error) => return self.command_error(sql, &error),
            },
        };
        self.emit(sql, &action, true)?;
        Ok(Flow::Continue)
    }

    fn command_error(&self, sql: &str, message: &str) -> Result<Flow, String> {
        self.emit(sql, message, false)?;
        Ok(Flow::Stop)
    }

    fn emit_special(&mut self, sql: &str, output: pgcli_special::Output) -> Result<(), String> {
        self.emit_table(
            sql,
            &Table {
                title: output.title,
                headers: output.headers,
                rows: output.rows,
                status: output.status,
                ..Table::default()
            },
            false,
        )
    }

    fn change_db(&mut self, argument: &str) -> Result<(), String> {
        let mut options = self.connection.clone();
        if argument.is_empty() {
            self.replace_connection(self.conn.reconnect()?);
        } else {
            if let Some(dsn) = self.config.get("alias_dsn", argument) {
                options.database = Some(dsn.into());
                options.dsn_alias = Some(argument.into());
            } else {
                options.dsn_alias = None;
                if argument.contains("://") || argument.contains('=') {
                    options.database = Some(argument.into());
                } else {
                    let mut args = argument.split_whitespace();
                    let set = |value: Option<&str>, prior: &str| {
                        Some(value.filter(|v| *v != "-").unwrap_or(prior).to_owned())
                    };
                    options.database = set(args.next(), &self.conn.database);
                    options.user = set(args.next(), &self.conn.user);
                    options.host = set(args.next(), &self.conn.host);
                    options.port = args
                        .next()
                        .filter(|s| *s != "-")
                        .map(str::parse)
                        .transpose()
                        .map_err(|_| "invalid port number")?
                        .or(Some(self.conn.port));
                }
            }
            match options.connect() {
                Ok(conn) => {
                    self.connection = options;
                    self.replace_connection(conn);
                }
                Err(error) => {
                    eprintln!("{error}");
                    println!("Previous connection kept");
                    return Ok(());
                }
            }
        }
        self.refresh_catalog();
        println!(
            "You are now connected to database \"{}\" as user \"{}\"",
            self.conn.database, self.conn.user
        );
        Ok(())
    }

    fn save_named(&mut self, name: &str, query: Option<String>) -> Result<(), String> {
        if name.contains(['\r', '\n', '=', '[', ']']) {
            return Err("Invalid named query name".into());
        }
        let mut updated = self.config.clone();
        if let Some(sql) = query {
            updated.set("named queries", name, sql);
        } else {
            updated.remove("named queries", name);
        }
        updated
            .save_section("named queries")
            .map_err(|e| e.to_string())?;
        self.complete.set_named_queries(
            updated
                .section("named queries")
                .iter()
                .map(|(name, _)| name.clone())
                .collect(),
        );
        self.config = updated;
        Ok(())
    }

    fn edit_command(&mut self, cmd: &MetaCommand) -> Result<Option<String>, String> {
        if matches!(cmd.name, r"\ef" | r"\ev") {
            let name = cmd.pattern.as_str();
            if name.is_empty() {
                return Err("A function or view name is required.".into());
            }
            let sql = if cmd.name == r"\ef" {
                "SELECT pg_get_functiondef(to_regprocedure($1))"
            } else {
                "SELECT 'CREATE OR REPLACE VIEW ' || to_regclass($1)::text || ' AS ' || pg_get_viewdef(to_regclass($1))"
            };
            let row = self
                .conn
                .client
                .query_one(sql, &[&name])
                .map_err(|e| execution::render_error(&e, sql, false))?;
            let source: Option<String> = row.try_get(0).map_err(|e| e.to_string())?;
            return edit_text(source.as_deref().ok_or("Object not found.")?, None);
        }
        let source = self.previous.as_deref().unwrap_or_default();
        let path = (!cmd.pattern.is_empty()).then(|| config::expand(without_quotes(&cmd.pattern)));
        edit_text(source, path.as_deref())
    }
}

fn without_quotes(text: &str) -> &str {
    for q in ['"', '\''] {
        if let Some(argument) = text.strip_prefix(q).and_then(|s| s.strip_suffix(q)) {
            return argument;
        }
    }
    text
}

fn list_dir(path: &Path) -> io::Result<String> {
    let mut names = Vec::new();
    if path.is_dir() {
        for entry in fs::read_dir(path)? {
            let entry = entry?;
            names.push((
                !entry.path().is_dir(),
                entry.file_name().to_string_lossy().into_owned(),
            ));
        }
    } else {
        fs::metadata(path)?;
        names.push((
            true,
            path.file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
        ));
    }
    names.sort_by_cached_key(|(file, name)| (*file, name.to_lowercase(), name.clone()));
    Ok(names
        .into_iter()
        .map(|(file, name)| if file { name } else { format!("{name}/") })
        .collect::<Vec<_>>()
        .join("\n"))
}

fn edit_text(text: &str, path: Option<&Path>) -> Result<Option<String>, String> {
    let tmp = path.is_none().then(|| {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        env::temp_dir().join(format!("pgcli-{}-{nonce}.sql", std::process::id()))
    });
    let path = path.or(tmp.as_deref()).ok_or("Cannot create editor file")?;
    if tmp.is_some() {
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        options
            .open(path)
            .and_then(|mut f| f.write_all(text.as_bytes()))
            .map_err(|e| e.to_string())?;
    }
    let edited = (|| {
        let editor = env::var("PSQL_EDITOR")
            .or_else(|_| env::var("EDITOR"))
            .or_else(|_| env::var("VISUAL"))
            .unwrap_or_else(|_| "vi".into());
        let mut command = local_program(&editor).map_err(|e| e.to_string())?;
        let status = command.arg(path).status().map_err(|e| e.to_string())?;
        if !status.success() {
            return Err("The editor exited with an error.".into());
        }
        fs::read_to_string(path).map_err(|e| e.to_string())
    })();
    if let Some(path) = tmp {
        let _ = fs::remove_file(path);
    }
    let edited: String = edited?;
    Ok((edited != text).then_some(edited))
}
