use crate::{
    keys::Modes,
    prompt::Transaction,
    sql::MultilineMode,
    style::{configured_style, write_cell},
};
use nu_ansi_term::Style;
use reedline::StatusLine;
use std::sync::{Arc, Mutex};

#[derive(Clone, Default)]
pub(crate) struct ServerStatus(pub Arc<Mutex<(Transaction, bool)>>);
pub(crate) struct Toolbar {
    modes: Modes,
    multiline: MultilineMode,
    server: ServerStatus,
    normal: Style,
    on: Style,
    off: Style,
    valid: Style,
    failed: Style,
}

impl Toolbar {
    pub(crate) fn new(
        modes: Modes,
        multiline: MultilineMode,
        server: ServerStatus,
        colors: &[(String, String)],
    ) -> Self {
        let style = |name, default| configured_style(colors, name, default);
        Self {
            modes,
            multiline,
            server,
            normal: style("bottom-toolbar", "bg:#222222 #aaaaaa"),
            on: style("bottom-toolbar.on", "bg:#222222 #ffffff"),
            off: style("bottom-toolbar.off", "bg:#222222 #888888"),
            valid: style(
                "bottom-toolbar.transaction.valid",
                "bg:#222222 #00ff5f bold",
            ),
            failed: style(
                "bottom-toolbar.transaction.failed",
                "bg:#222222 #ff005f bold",
            ),
        }
    }
}
impl StatusLine for Toolbar {
    fn status(&mut self, _: &str, _: usize, columns: u16, color: bool) -> String {
        let mut text = String::new();
        let mut room = usize::from(columns);
        let mut append = |label, style| {
            if room > 0 {
                room -= write_cell(&mut text, label, room, style, color, false);
            }
        };
        let state = |enabled| if enabled { self.on } else { self.off };
        append(" ", self.normal);
        append(
            if self.modes.smart() {
                "[F2] Smart Completion: ON  "
            } else {
                "[F2] Smart Completion: OFF  "
            },
            state(self.modes.smart()),
        );
        append(
            if self.modes.multiline() {
                "[F3] Multiline: ON  "
            } else {
                "[F3] Multiline: OFF  "
            },
            state(self.modes.multiline()),
        );
        if self.modes.multiline() {
            append(
                match self.multiline {
                    MultilineMode::Psql => " (Semi-colon [;] will end the line) ",
                    MultilineMode::Safe => " ([Esc] [Enter] to execute]) ",
                },
                self.normal,
            );
        }
        append(
            if self.modes.vi() {
                if self.modes.navigation() {
                    "[F4] Vi-mode (N)  "
                } else {
                    "[F4] Vi-mode (I)  "
                }
            } else {
                "[F4] Emacs-mode  "
            },
            self.normal,
        );
        append(
            if self.modes.explain() {
                "[F5] Explain: ON "
            } else {
                "[F5] Explain: OFF "
            },
            self.normal,
        );
        let (tx, refreshing) = *self.server.0.lock().unwrap_or_else(|e| e.into_inner());
        match tx {
            Transaction::Active => append("     Transaction", self.valid),
            Transaction::Failed => append("     Failed transaction", self.failed),
            _ => (),
        }
        if refreshing {
            append("     Refreshing completions...", self.normal);
        }
        if color {
            write_cell(&mut text, "", room, self.normal, true, true);
        }
        text
    }
}
