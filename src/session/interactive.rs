//! Terminal event loop, history and transaction-aware exit.
use super::{Flow, Session, configured_path, read_line};
use crate::cli;
use clap::ArgMatches;
use pgterm_terminal::{Editor, Input, MultilineMode, Transaction};
use std::fs;

impl Session {
    pub(super) fn interactive(&mut self, args: &ArgMatches) -> Result<(), String> {
        let editor_settings = pgterm_terminal::Settings {
            wider_completion_menu: self.config.boolean("wider_completion_menu"),
            min_num_menu_lines: self.config.main("min_num_menu_lines").parse().unwrap_or(4),
            multiline: self.config.boolean("multi_line"),
            multiline_mode: if self.config.main("multi_line_mode") == "safe" {
                MultilineMode::Safe
            } else {
                MultilineMode::Psql
            },
            vi: self.config.boolean("vi"),
            smart: self.config.boolean("smart_completion"),
            show_toolbar: self.config.boolean("show_bottom_toolbar"),
            auto_suggest: self.config.boolean("auto_suggest"),
            prompt: cli::value(args, "prompt")
                .unwrap_or_else(|| self.config.main("prompt"))
                .into(),
            prompt_dsn: cli::value(args, "prompt-dsn").map(str::to_owned),
            continuation: self.config.main("multiline_continuation_char").into(),
            history_file: Some(configured_path(self.config.main("history_file"), "history")),
            syntax_theme: self.config.main("syntax_style").into(),
            syntax_colors: self.config.section("colors").to_vec(),
        };
        if let Some(history) = editor_settings.history_file.as_deref() {
            if let Some(parent) = history.parent().filter(|p| !p.as_os_str().is_empty()) {
                fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
            if let Ok(entries) = pgterm_terminal::history::read_history(history) {
                self.complete.load_history(&entries);
            }
        }
        self.editing = true;
        self.refresh_catalog();
        let mut editor =
            Editor::with_completion_source(editor_settings, Box::new(self.complete.clone()))
                .map_err(|e| e.to_string())?;
        if !self.less_chatty && self.virtual_database() {
            println!(
                "Server: PgBouncer\n{} (Rust) {}",
                cli::ROOT,
                env!("CARGO_PKG_VERSION")
            );
        } else if !self.less_chatty {
            let version: String = self
                .conn
                .client
                .query_one("SHOW server_version", &[])
                .ok()
                .and_then(|r| r.try_get(0).ok())
                .unwrap_or_default();
            println!(
                "Server: PostgreSQL {version}\n{} (Rust) {}",
                cli::ROOT,
                env!("CARGO_PKG_VERSION")
            );
        }
        self.update_identity();
        loop {
            if let Some(prompt) = self.prompt_override.take() {
                editor.set_prompt(prompt);
            }
            self.info.local_time = chrono::Local::now().format("%c").to_string();
            match editor.read(&self.info, self.refresh.running()) {
                Ok(Input::End) => {
                    if self.allow_exit()? {
                        break;
                    }
                }
                Ok(Input::Interrupted) => continue,
                Ok(Input::Submitted(sql)) => {
                    #[cfg(feature = "embedded")]
                    if self.capture_result && !matches!(sql.trim(), r"\q" | "quit" | "exit" | ":q")
                    {
                        self.return_table = None;
                    }
                    self.explain = editor.modes().explain();
                    match self.batch(&sql, true, 0) {
                        Ok(Flow::Edit(text)) => editor.set_buffer(text),
                        Ok(Flow::Quit) => {
                            if self.allow_exit()? {
                                break;
                            }
                        }
                        Ok(_) => (),
                        Err(e) => eprintln!("{e}"),
                    }
                }
                Err(error) => return Err(error.to_string()),
            }
        }
        if !self.less_chatty {
            println!("Goodbye!");
        }
        Ok(())
    }

    fn allow_exit(&mut self) -> Result<bool, String> {
        if self.info.transaction != Transaction::Active {
            return Ok(true);
        }
        loop {
            print!(
                "A transaction is ongoing. Choose `c` to COMMIT, `r` to ROLLBACK, `a` to abort exit, `force` to exit anyway. [a]: "
            );
            let choice = read_line();
            match choice.trim().to_ascii_lowercase().as_str() {
                "" | "a" => return Ok(false),
                "force" => return Ok(true),
                "c" => return Ok(self.single("COMMIT", true, 0)? == Flow::Continue),
                "r" => return Ok(self.single("ROLLBACK", true, 0)? == Flow::Continue),
                _ => (),
            }
        }
    }
}
