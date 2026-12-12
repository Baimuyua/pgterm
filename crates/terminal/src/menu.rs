use crate::{
    keys::{MENU_NAME, Modes},
    style::{configured_style, write_cell},
};
use nu_ansi_term::Style;
use reedline::{
    Completer, Editor, InputMode, Menu, MenuEvent, MenuSettings, Painter, Suggestion,
    menu_functions::{replace_in_buffer, resolve_completer_input},
};
use unicode_width::UnicodeWidthStr;

const MAX_ROWS: u16 = 16;

pub(crate) struct CompletionMenu {
    settings: MenuSettings,
    modes: Modes,
    smart: bool,
    active: bool,
    values: Vec<Suggestion>,
    selected: Option<usize>,
    cursor: (u16, u16),
    rows: u16,
    left: usize,
    label_width: usize,
    meta_width: usize,
    label: Style,
    label_selected: Style,
    meta: Style,
    meta_selected: Style,
    scrollbar: Style,
}

impl CompletionMenu {
    pub(crate) fn new(modes: Modes, colors: &[(String, String)]) -> Self {
        let style = |name, default| configured_style(colors, name, default);
        Self {
            settings: MenuSettings::default()
                .with_name(MENU_NAME)
                .with_marker("")
                .with_input_mode(InputMode::FullBuffer),
            smart: modes.smart(),
            modes,
            active: false,
            values: Vec::new(),
            selected: None,
            cursor: (0, 0),
            rows: 0,
            left: 0,
            label_width: 0,
            meta_width: 0,
            label: style("completion-menu.completion", "bg:#008888 #ffffff"),
            label_selected: style("completion-menu.completion.current", "bg:#ffffff #000000"),
            meta: style("completion-menu.meta.completion", "bg:#448888 #ffffff"),
            meta_selected: style(
                "completion-menu.meta.completion.current",
                "bg:#44aaaa #000000",
            ),
            scrollbar: style("scrollbar", "bg:#00aaaa"),
        }
    }

    fn scroll(&mut self, backwards: bool) {
        let len = self.values.len();
        if len > 0 {
            self.selected = Some(match (self.selected, backwards) {
                (None, false) => 0,
                (None, true) => len - 1,
                (Some(index), false) => (index + 1) % len,
                (Some(index), true) => (index + len - 1) % len,
            });
        }
    }
}

fn label(suggestion: &Suggestion) -> &str {
    suggestion
        .display_override
        .as_deref()
        .unwrap_or(&suggestion.value)
}

fn metadata(suggestion: &Suggestion) -> &str {
    suggestion.description.as_deref().unwrap_or("")
}

impl Menu for CompletionMenu {
    fn settings(&self) -> &MenuSettings {
        &self.settings
    }

    fn is_active(&self) -> bool {
        self.active
    }

    fn set_active(&mut self, active: bool) {
        self.active = active;
    }

    fn clear_input(&mut self) {
        self.values.clear();
        self.reset_position();
    }

    fn menu_event(&mut self, event: MenuEvent) {
        self.handle_menu_event(&event);
        match event {
            MenuEvent::NextElement | MenuEvent::MoveDown => self.scroll(false),
            MenuEvent::PreviousElement | MenuEvent::MoveUp => self.scroll(true),
            MenuEvent::Edit(_) => self.reset_position(),
            _ => {}
        }
    }

    fn completes_while_typing(&self) -> bool {
        true
    }

    fn has_selection(&self) -> bool {
        self.selected.is_some()
    }

    fn shows_history_hint(&self) -> bool {
        self.selected.is_none()
    }

    fn can_quick_complete(&self) -> bool {
        false
    }

    fn can_partially_complete(&mut self, _: bool, _: &mut Editor, _: &mut dyn Completer) -> bool {
        false
    }

    fn reset_position(&mut self) {
        self.selected = None;
    }

    fn update_values(&mut self, editor: &mut Editor, completer: &mut dyn Completer) {
        let (input, pos) = resolve_completer_input(editor, &mut None, &self.settings);
        let before = input.get(..pos).unwrap_or_default();
        self.smart = self.modes.smart();
        self.values = if before.trim_end().ends_with(';') {
            Vec::new()
        } else {
            completer.complete(&input, pos).suggestions().to_vec()
        };
        self.active = !self.values.is_empty();
        self.reset_position();
    }

    fn update_working_details(
        &mut self,
        editor: &mut Editor,
        completer: &mut dyn Completer,
        painter: &Painter,
    ) {
        if self.smart != self.modes.smart() {
            self.update_values(editor, completer);
        }
        let columns = usize::from(painter.screen_width());
        // Leave room for the cursor row and the bottom toolbar on short screens.
        self.rows = MAX_ROWS
            .min(self.values.len().try_into().unwrap_or(u16::MAX))
            .min(
                painter
                    .screen_height()
                    .saturating_sub(self.cursor.1.saturating_add(2)),
            );
        self.label_width = self
            .values
            .iter()
            .map(|item| label(item).width())
            .max()
            .unwrap_or_default()
            .saturating_add(2)
            .min(columns.saturating_sub(1));
        let meta_width = self
            .values
            .iter()
            .map(|item| metadata(item).width())
            .max()
            .unwrap_or_default();
        self.meta_width = if meta_width > 0 {
            (meta_width + 2).min(columns.saturating_sub(self.label_width + 1))
        } else {
            0
        };
        self.left = usize::from(self.cursor.0)
            .min(columns.saturating_sub(self.label_width + self.meta_width + 1));
    }

    fn set_cursor_pos(&mut self, pos: (u16, u16)) {
        self.cursor = pos;
    }

    fn replace_in_buffer(&self, editor: &mut Editor) {
        let selected = self.selected.and_then(|index| self.values.get(index));
        replace_in_buffer(selected.cloned(), editor, None);
    }

    fn menu_required_lines(&self, _: u16) -> u16 {
        self.rows
    }

    fn menu_string(&self, available_lines: u16, color: bool) -> String {
        let rows = usize::from(self.rows.min(available_lines));
        let selected = self.selected.unwrap_or_default();
        let start = (selected + 1).saturating_sub(rows);
        let mut output = String::new();
        for (index, item) in self.values.iter().enumerate().skip(start).take(rows) {
            if index != start {
                output.push_str("\r\n");
            }
            output.push_str(&" ".repeat(self.left));
            let selected = self.selected == Some(index);
            let cell_style = if selected {
                self.label_selected
            } else {
                self.label
            };
            let cell = format!(" {}", label(item));
            write_cell(
                &mut output,
                &cell,
                self.label_width,
                cell_style,
                color,
                true,
            );
            if self.meta_width != 0 {
                let meta_style = if selected {
                    self.meta_selected
                } else {
                    self.meta
                };
                let cell = format!(" {}", metadata(item));
                write_cell(&mut output, &cell, self.meta_width, meta_style, color, true);
            }
            if self.values.len() > rows {
                let thumb_start = start * rows / self.values.len();
                let thumb_end = (start + rows) * rows / self.values.len();
                let style =
                    if (thumb_start..thumb_end.max(thumb_start + 1)).contains(&(index - start)) {
                        self.scrollbar
                    } else {
                        Style::new().on(nu_ansi_term::Color::Rgb(51, 51, 51))
                    };
                write_cell(&mut output, " ", 1, style, color, true);
            }
        }
        output
    }

    fn min_rows(&self) -> u16 {
        self.rows.min(1)
    }

    fn get_values(&self) -> &[Suggestion] {
        &self.values
    }

    fn is_visible(&self) -> bool {
        self.active && self.rows > 0 && self.label_width > 0
    }
}
