//! Operational events only. The separate query capture is explicitly opt-in.
use super::{Config, configured_path, open_append};
use std::{fmt, fs, io::Write};

#[derive(Clone, Copy, PartialEq, PartialOrd)]
pub(super) enum Level {
    Debug,
    Info,
    Warning,
    Error,
    Critical,
}
use Level::*;

impl Level {
    fn name(self) -> &'static str {
        match self {
            Debug => "DEBUG",
            Info => "INFO",
            Warning => "WARNING",
            Error => "ERROR",
            Critical => "CRITICAL",
        }
    }
}

pub(super) struct Diagnostics(Option<(Level, fs::File)>);
impl Diagnostics {
    pub(super) fn new(config: &Config) -> Result<Self, String> {
        let level = config.main("log_level");
        if level.eq_ignore_ascii_case("none") {
            return Ok(Self(None));
        }
        let threshold = [Debug, Info, Warning, Error, Critical]
            .into_iter()
            .find(|l| l.name().eq_ignore_ascii_case(level))
            .ok_or("Invalid log_level")?;
        let path = configured_path(config.main("log_file"), "log");
        if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let log = Self(Some((threshold, open_append(&path)?)));
        log.record(
            Debug,
            format_args!("Initializing {} logging.", crate::cli::ROOT),
        );
        Ok(log)
    }

    pub(super) fn record(&self, level: Level, event: fmt::Arguments<'_>) {
        if let Some((threshold, mut file)) = self.0.as_ref().map(|(t, f)| (*t, f))
            && level >= threshold
        {
            let _ = writeln!(
                file,
                "{} ({}) {} {} - {event}",
                chrono::Local::now().format("%Y-%m-%d %H:%M:%S%.3f"),
                std::process::id(),
                crate::cli::ROOT,
                level.name()
            );
        }
    }
}
