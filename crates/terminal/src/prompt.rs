use reedline::{Prompt, PromptEditMode, PromptHistorySearch};
use std::{borrow::Cow, net::IpAddr};
use unicode_width::UnicodeWidthStr;

pub const DEFAULT_PROMPT: &str = r"\u@\h:\d> ";

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum Transaction {
    #[default]
    Idle,
    Active,
    Failed,
    Disconnected,
}
impl Transaction {
    pub fn indicator(self) -> &'static str {
        match self {
            Self::Idle => "",
            Self::Active => "*",
            Self::Failed => "!",
            Self::Disconnected => "?",
        }
    }
}

#[derive(Debug, Default, Clone)]
pub struct ConnectionInfo {
    pub user: String,
    pub host: String,
    pub database: String,
    pub port: Option<u16>,
    pub pid: Option<i32>,
    pub superuser: bool,
    pub transaction: Transaction,
    pub dsn_alias: String,
    pub service: String,
    /// Date/time as displayed by the session, already formatted for its locale.
    pub local_time: String,
}
impl ConnectionInfo {
    fn short_host(&self) -> &str {
        if self.host.parse::<IpAddr>().is_ok() {
            &self.host
        } else {
            self.host.split([',', '.']).next().unwrap_or("")
        }
    }

    fn expand(&self, fmt: &str) -> String {
        fn present(s: &str) -> &str {
            if s.is_empty() { "(none)" } else { s }
        }
        fmt.replace(r"\dsn_alias", &self.dsn_alias)
            .replace(r"\service", &self.service)
            .replace(r"\t", &self.local_time)
            .replace(r"\u", present(&self.user))
            .replace(r"\H", present(&self.host))
            .replace(r"\h", present(self.short_host()))
            .replace(r"\d", present(&self.database))
            .replace(r"\p", &self.port.unwrap_or(5432).to_string())
            .replace(
                r"\i",
                &self.pid.map_or_else(|| "None".into(), |id| id.to_string()),
            )
            .replace(r"\#", if self.superuser { "#" } else { ">" })
            .replace(r"\n", "\n")
            .replace(r"\T", self.transaction.indicator())
    }
    pub fn prompt(&self, normal: &str, dsn: Option<&str>) -> String {
        let fmt = if self.dsn_alias.is_empty() {
            normal
        } else {
            dsn.unwrap_or(normal)
        };
        let mut text = self.expand(fmt);
        if fmt == DEFAULT_PROMPT && text.chars().count() > 30 {
            text = self.expand(r"\d> ");
        }
        text.replace(r"\x1b", "\x1b")
    }
}

pub(crate) struct SqlPrompt {
    pub left: String,
    pub continuation: String,
}
impl SqlPrompt {
    pub fn new(left: String, padding: &str) -> Self {
        // SGR style sequences don't occupy terminal columns.
        let mut visible = String::new();
        let mut chars = left.rsplit('\n').next().unwrap_or("").chars().peekable();
        while let Some(ch) = chars.next() {
            if ch == '\x1b' && chars.next_if_eq(&'[').is_some() {
                for c in chars.by_ref() {
                    if ('@'..='~').contains(&c) {
                        break;
                    }
                }
            } else {
                visible.push(ch);
            }
        }
        let continuation = padding.repeat(visible.width().saturating_sub(1)) + " ";
        Self { left, continuation }
    }
}
impl Prompt for SqlPrompt {
    fn get_prompt_color(&self) -> nu_ansi_term::Color {
        nu_ansi_term::Color::Default
    }

    fn render_prompt_left(&self) -> Cow<'_, str> {
        (&self.left).into()
    }
    fn render_prompt_right(&self) -> Cow<'_, str> {
        "".into()
    }
    fn render_prompt_indicator(&self, _: PromptEditMode) -> Cow<'_, str> {
        "".into()
    }
    fn render_prompt_multiline_indicator(&self) -> Cow<'_, str> {
        (&self.continuation).into()
    }
    fn render_prompt_history_search_indicator(&self, search: PromptHistorySearch) -> Cow<'_, str> {
        reedline::DefaultPrompt::default()
            .render_prompt_history_search_indicator(search)
            .into_owned()
            .into()
    }
}
