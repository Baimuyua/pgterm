use crate::{
    Catalog, ConnectionInfo, DEFAULT_PROMPT, Modes, MultilineMode,
    completion::{CompletionSource, SourceAdapter, SqlCompleter},
    highlight::SqlHighlighter,
    history::{HistoryHinter, append_history, find_ignoring_case, read_history},
    keys::{PgKeys, SqlValidator},
    menu::CompletionMenu,
    prompt::SqlPrompt,
    status::{ServerStatus, Toolbar},
};
use reedline::{
    EditCommand, FileBackedHistory, History, HistoryItem, Reedline, ReedlineMenu, Signal,
};
use std::{io, path::PathBuf};

pub struct Settings {
    pub multiline: bool,
    pub multiline_mode: MultilineMode,
    pub vi: bool,
    pub smart: bool,
    pub wider_completion_menu: bool,
    pub min_num_menu_lines: usize,
    pub show_toolbar: bool,
    pub auto_suggest: bool,
    pub history_file: Option<PathBuf>,
    pub prompt: String,
    pub prompt_dsn: Option<String>,
    pub continuation: String,
    pub syntax_theme: String,
    pub syntax_colors: Vec<(String, String)>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            multiline: false,
            multiline_mode: MultilineMode::Psql,
            vi: false,
            smart: true,
            wider_completion_menu: false,
            min_num_menu_lines: 4,
            show_toolbar: true,
            auto_suggest: true,
            history_file: None,
            prompt: DEFAULT_PROMPT.into(),
            prompt_dsn: None,
            continuation: String::new(),
            syntax_theme: "default".into(),
            syntax_colors: vec![],
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Input {
    Submitted(String),
    Interrupted,
    End,
}

pub struct Editor {
    engine: Reedline,
    settings: Settings,
    modes: Modes,
    status: ServerStatus,
    catalog: Catalog,
    last_entry: Option<String>,
}
impl Editor {
    pub fn new(settings: Settings) -> io::Result<Self> {
        Self::build(settings, None)
    }
    pub fn with_completion_source(
        settings: Settings,
        source: Box<dyn CompletionSource>,
    ) -> io::Result<Self> {
        Self::build(settings, Some(source))
    }
    fn build(settings: Settings, source: Option<Box<dyn CompletionSource>>) -> io::Result<Self> {
        let modes = Modes::new(settings.smart, settings.multiline, settings.vi);
        let catalog = Catalog::default();
        let status = ServerStatus::default();
        let entries = settings
            .history_file
            .as_deref()
            .map(read_history)
            .transpose()?
            .unwrap_or_default();
        let mut memory = FileBackedHistory::new(usize::max(100_000, entries.len() + 1))
            .map_err(io::Error::other)?
            .with_substring_search(find_ignoring_case);
        let mut last_entry = None;
        for entry in entries {
            memory
                .save(HistoryItem::from_command_line(&entry))
                .map_err(io::Error::other)?;
            last_entry = Some(entry);
        }
        let completer: Box<dyn reedline::Completer + Send> = match source {
            Some(source) => Box::new(SourceAdapter(source, modes.clone())),
            None => Box::new(SqlCompleter {
                catalog: catalog.clone(),
                modes: modes.clone(),
            }),
        };
        let mut engine = Reedline::create()
            .use_bracketed_paste(true)
            .with_menu_reserve(settings.min_num_menu_lines.try_into().unwrap_or(u16::MAX))
            .with_history(Box::new(memory))
            .with_highlighter(Box::new(SqlHighlighter::new(
                &settings.syntax_theme,
                &settings.syntax_colors,
            )))
            .with_completer(completer)
            .with_edit_mode(Box::new(PgKeys::new(modes.clone(), &settings)))
            .with_validator(Box::new(SqlValidator(
                modes.clone(),
                settings.multiline_mode,
            )))
            .with_menu(ReedlineMenu::EngineCompleter(Box::new(
                CompletionMenu::new(modes.clone(), &settings),
            )));
        if settings.auto_suggest {
            engine = engine.with_hinter(Box::new(HistoryHinter::new(&settings.syntax_colors)));
        } else {
            engine = engine.disable_hints();
        }
        if settings.show_toolbar {
            engine = engine.with_bottom_status_line(Box::new(Toolbar::new(
                modes.clone(),
                settings.multiline_mode,
                status.clone(),
                &settings.syntax_colors,
            )));
        }
        Ok(Self {
            engine,
            settings,
            modes,
            status,
            catalog,
            last_entry,
        })
    }
    pub fn modes(&self) -> &Modes {
        &self.modes
    }
    pub fn catalog(&self) -> Catalog {
        self.catalog.clone()
    }
    pub fn set_prompt(&mut self, prompt: String) {
        self.settings.prompt = prompt;
    }

    /// Prefill the next prompt without submitting it or adding it to history.
    pub fn set_buffer(&mut self, text: String) {
        self.engine
            .run_edit_commands(&[EditCommand::Clear, EditCommand::InsertString(text)]);
    }

    /// Returns one submitted buffer; SQL execution and transaction decisions
    /// belong to the caller. Ctrl-C never returns a partially typed statement.
    pub fn read(&mut self, info: &ConnectionInfo, refreshing: bool) -> io::Result<Input> {
        *self.status.0.lock().unwrap_or_else(|e| e.into_inner()) = (info.transaction, refreshing);
        let prompt = SqlPrompt::new(
            info.prompt(&self.settings.prompt, self.settings.prompt_dsn.as_deref()),
            &self.settings.continuation,
        );
        match self.engine.read_line(&prompt)? {
            Signal::Success(text) => {
                if !text.is_empty() && self.last_entry.as_ref() != Some(&text) {
                    if let Some(path) = &self.settings.history_file {
                        append_history(path, &text)?;
                    }
                    self.last_entry = Some(text.clone());
                }
                Ok(Input::Submitted(text))
            }
            Signal::CtrlC(_) | Signal::ExternalBreak(_) => Ok(Input::Interrupted),
            Signal::CtrlD => Ok(Input::End),
            _ => Err(io::Error::other("unexpected terminal event")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefilled_sql_remains_editable_and_unsubmitted() {
        let mut editor = Editor::new(Settings::default()).unwrap();
        editor.set_buffer("select 1;".into());
        editor.set_buffer("select '表'\nfrom demo;".into());
        let engine = &mut editor.engine;
        assert_eq!(engine.current_buffer_contents(), "select '表'\nfrom demo;");
        assert_eq!(
            engine.current_insertion_point(),
            engine.current_buffer_contents().len()
        );
        engine.run_edit_commands(&[EditCommand::Backspace]);
        assert_eq!(engine.current_buffer_contents(), "select '表'\nfrom demo");
        assert_eq!(engine.history().count_all().unwrap(), 0);
        assert!(editor.last_entry.is_none());
    }
}
