use crate::sql::{MultilineMode, enter_submits};
use reedline::{
    EditCommand, EditMode, Emacs, KeyCode, KeyModifiers, Keybindings, PromptEditMode,
    ReedlineEvent as Event, ReedlineRawEvent, ValidationResult, Validator, Vi,
    default_emacs_keybindings, default_vi_insert_keybindings, default_vi_normal_keybindings,
    default_vi_visual_keybindings,
};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering::Relaxed},
};

#[derive(Default)]
struct Toggles {
    smart: AtomicBool,
    multiline: AtomicBool,
    vi: AtomicBool,
    explain: AtomicBool,
    navigation: AtomicBool,
}
#[derive(Clone, Default)]
pub struct Modes(Arc<Toggles>);
impl Modes {
    pub(crate) fn new(smart: bool, multiline: bool, vi: bool) -> Self {
        let state = Self::default();
        state.0.smart.store(smart, Relaxed);
        state.0.multiline.store(multiline, Relaxed);
        state.0.vi.store(vi, Relaxed);
        state
    }
    pub fn smart(&self) -> bool {
        self.0.smart.load(Relaxed)
    }
    pub fn multiline(&self) -> bool {
        self.0.multiline.load(Relaxed)
    }
    pub fn vi(&self) -> bool {
        self.0.vi.load(Relaxed)
    }
    pub fn explain(&self) -> bool {
        self.0.explain.load(Relaxed)
    }
    pub(crate) fn navigation(&self) -> bool {
        self.0.navigation.load(Relaxed)
    }
}

pub(crate) struct SqlValidator(pub Modes, pub MultilineMode);
impl Validator for SqlValidator {
    fn validate(&self, text: &str) -> ValidationResult {
        if enter_submits(text, self.0.multiline(), self.1) {
            ValidationResult::Complete
        } else {
            ValidationResult::Incomplete
        }
    }
}

const MENU: &str = "pgterm_completions";
pub(crate) const MENU_NAME: &str = MENU;
fn bind(mut keys: Keybindings, wider: bool) -> Keybindings {
    for (n, name) in [(2, "smart"), (3, "multiline"), (4, "vi"), (5, "explain")] {
        keys.add_binding(
            KeyModifiers::NONE,
            KeyCode::F(n),
            Event::ExecuteHostCommand(name.into()),
        );
    }
    keys.add_binding(
        KeyModifiers::NONE,
        KeyCode::Tab,
        Event::UntilFound(vec![
            Event::IndentContinuation(4),
            Event::Multiple(vec![Event::Menu(MENU.into()), Event::MenuNext]),
        ]),
    );
    keys.add_binding(
        KeyModifiers::CONTROL,
        KeyCode::Char(' '),
        Event::UntilFound(vec![Event::MenuNext, Event::Menu(MENU.into())]),
    );
    for (modifiers, left, right) in [
        (KeyModifiers::NONE, KeyCode::Left, KeyCode::Right),
        (
            KeyModifiers::CONTROL,
            KeyCode::Char('b'),
            KeyCode::Char('f'),
        ),
    ] {
        let mut back = vec![Event::Multiple(vec![Event::Esc, Event::Left])];
        let mut forward = vec![
            Event::HistoryHintComplete,
            Event::Multiple(vec![Event::Esc, Event::Right]),
        ];
        if wider && modifiers == KeyModifiers::NONE {
            back.insert(0, Event::MenuLeft);
            forward.insert(0, Event::MenuRight);
        }
        keys.add_binding(modifiers, left, Event::UntilFound(back));
        keys.add_binding(modifiers, right, Event::UntilFound(forward));
    }
    keys.add_binding(
        KeyModifiers::CONTROL,
        KeyCode::Char('p'),
        Event::Multiple(vec![Event::Esc, Event::PreviousHistory]),
    );
    keys.add_binding(
        KeyModifiers::CONTROL,
        KeyCode::Char('n'),
        Event::Multiple(vec![Event::Esc, Event::NextHistory]),
    );
    keys.add_binding(
        KeyModifiers::ALT,
        KeyCode::Enter,
        Event::ExecuteHostCommand("alt-enter".into()),
    );
    keys
}

pub(crate) struct PgKeys {
    modes: Modes,
    multiline_mode: MultilineMode,
    emacs: Emacs,
    vi: Vi,
    after_esc: bool,
}
impl PgKeys {
    pub fn new(modes: Modes, settings: &crate::Settings) -> Self {
        let bindings = |keys| bind(keys, settings.wider_completion_menu);
        Self {
            modes,
            multiline_mode: settings.multiline_mode,
            after_esc: false,
            emacs: Emacs::new(bindings(default_emacs_keybindings())),
            vi: Vi::new(
                bindings(default_vi_insert_keybindings()),
                bindings(default_vi_normal_keybindings()),
                bindings(default_vi_visual_keybindings()),
            ),
        }
    }
    fn active(&mut self) -> &mut dyn EditMode {
        if self.modes.vi() {
            &mut self.vi
        } else {
            &mut self.emacs
        }
    }
    fn alt_enter(&self) -> Event {
        if self.modes.multiline() && self.multiline_mode == MultilineMode::Safe {
            Event::Submit
        } else {
            Event::Edit(vec![EditCommand::InsertNewline])
        }
    }

    fn map_event(&mut self, parsed: Event) -> Event {
        let after_esc = std::mem::replace(&mut self.after_esc, parsed == Event::Esc);
        let nav = matches!(
            self.vi.edit_mode(),
            PromptEditMode::Vi(reedline::PromptViMode::Normal)
        );
        self.modes.0.navigation.store(nav, Relaxed);
        if let Event::ExecuteHostCommand(ref cmd) = parsed {
            let flag = match cmd.as_str() {
                "smart" => &self.modes.0.smart,
                "multiline" => &self.modes.0.multiline,
                "vi" => &self.modes.0.vi,
                "explain" => &self.modes.0.explain,
                "alt-enter" => return self.alt_enter(),
                _ => return parsed,
            };
            flag.fetch_xor(true, Relaxed);
            return Event::Repaint;
        }
        if matches!(parsed, Event::Enter | Event::SubmitOrNewline)
            && after_esc
            && (!self.modes.vi() || self.multiline_mode == MultilineMode::Safe)
        {
            return self.alt_enter();
        }
        // Reedline routes a plain Enter to history search, then the selected
        // menu item, then the validator. A Multiple event bypasses search.
        parsed
    }
}
impl EditMode for PgKeys {
    fn parse_event(&mut self, raw: ReedlineRawEvent) -> Event {
        let parsed = self.active().parse_event(raw);
        self.map_event(parsed)
    }
    fn edit_mode(&self) -> PromptEditMode {
        if self.modes.vi() {
            self.vi.edit_mode()
        } else {
            self.emacs.edit_mode()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reverse_search_receives_an_unwrapped_enter() {
        let mut keys = PgKeys::new(Modes::default(), &crate::Settings::default());
        assert_eq!(keys.map_event(Event::SearchHistory), Event::SearchHistory);
        assert_eq!(keys.map_event(Event::Enter), Event::Enter);
        assert_eq!(keys.map_event(Event::Esc), Event::Esc);
        assert_eq!(
            keys.map_event(Event::Enter),
            Event::Edit(vec![EditCommand::InsertNewline])
        );
    }

    #[test]
    fn tab_offers_blank_line_indent_before_completion_in_both_modes() {
        for keys in [default_emacs_keybindings(), default_vi_insert_keybindings()] {
            assert_eq!(
                bind(keys, false).find_binding(KeyModifiers::NONE, KeyCode::Tab),
                Some(Event::UntilFound(vec![
                    Event::IndentContinuation(4),
                    Event::Multiple(vec![Event::Menu(MENU.into()), Event::MenuNext]),
                ]))
            );
        }
    }
}
