use super::Command;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Pager {
    Off,
    Long,
    #[default]
    Always,
}

#[derive(Debug, Clone, Default)]
pub struct Settings {
    pub timing: bool,
    pub expanded: bool,
    pub auto_expand: bool,
    pub verbose_errors: bool,
    pub quiet: bool,
    pub pager: Pager,
    pub default_pager: String,
    pub pager_command: String,
}

impl Settings {
    /// Return the exact status of a local command, leaving IO to the host.
    pub fn apply(&mut self, cmd: &Command) -> Option<String> {
        let argument = cmd.pattern.as_str();
        Some(match cmd.name {
            r"\echo" | r"\qecho" => argument.to_owned(),
            r"\timing" => {
                self.timing = !self.timing;
                format!("Timing is {}.", if self.timing { "on" } else { "off" })
            }
            r"\x" if argument == "auto" => {
                self.auto_expand = true;
                self.expanded = false;
                "Expanded display is used automatically.".into()
            }
            r"\x" => {
                self.expanded = flag(argument, self.expanded || self.auto_expand);
                self.auto_expand = self.expanded;
                format!(
                    "Expanded display is {}.",
                    if self.expanded { "on" } else { "off" }
                )
            }
            r"\v" => {
                self.verbose_errors = flag(argument, self.verbose_errors);
                // The off branch in pgcli.main.toggle_verbose_errors only emits "off.".
                if self.verbose_errors {
                    "Verbose errors on."
                } else {
                    "off."
                }
                .into()
            }
            r"\nq" => {
                self.quiet = !self.quiet;
                format!(
                    "Named query quiet mode: {}",
                    if self.quiet { "ON" } else { "OFF" }
                )
            }
            r"\pset" => {
                let mut args = argument.splitn(3, ' ');
                let key = args.next().unwrap_or_default();
                if key != "pager" {
                    return Some(format!("'{key}' is currently not supported by pset"));
                }
                self.pager = match args.next() {
                    Some("off") => Pager::Off,
                    Some("on") => Pager::Long,
                    Some("always") => Pager::Always,
                    _ if self.pager == Pager::Long => Pager::Off,
                    _ => Pager::Long,
                };
                match self.pager {
                    Pager::Off => "Pager usage is off.",
                    Pager::Long => "Pager is used for long output.",
                    Pager::Always => "Pager is always used.",
                }
                .into()
            }
            r"\pager" if argument.is_empty() => {
                self.pager_command.clone_from(&self.default_pager);
                if self.default_pager.is_empty() {
                    "Pager reset to system default.".into()
                } else {
                    format!(
                        "Reset pager back to default. Default: {}",
                        self.default_pager
                    )
                }
            }
            r"\pager" => {
                self.pager_command = argument.to_owned();
                format!("PAGER set to {argument}.")
            }
            _ => return None,
        })
    }
}

fn flag(argument: &str, current: bool) -> bool {
    match argument {
        "on" => true,
        "off" => false,
        _ => !current,
    }
}
