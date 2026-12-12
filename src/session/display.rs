//! Output routing to the terminal, log files and the external pager.
use super::{Session, append, local_program};
use pgcli::output::{Format, Table};
use pgcli_special::Pager;
use std::{
    io::{self, IsTerminal, Write},
    process::Stdio,
};

impl Session {
    pub(super) fn emit_table(
        &mut self,
        sql: &str,
        table: &Table,
        vertical: bool,
    ) -> Result<(), String> {
        let expanded = vertical || self.settings.expanded;
        let auto_expand =
            self.settings.auto_expand && !self.tuples && !expanded && self.format != "vertical";
        let format = Format {
            name: &self.format,
            null: self.config.main("null_string"),
            tuples: self.tuples,
            expanded,
            terminal_width: auto_expand
                .then(|| {
                    crossterm::terminal::size()
                        .ok()
                        .map(|(w, _)| usize::from(w))
                })
                .flatten(),
            max_field_width: self
                .config
                .main("max_field_width")
                .parse::<usize>()
                .ok()
                .filter(|w| *w > 0),
            integer_format: self
                .config
                .get("data_formats", "decimal")
                .unwrap_or_default(),
            float_format: self.config.get("data_formats", "float").unwrap_or_default(),
            date_formats: self.config.section("column_date_formats"),
        };
        self.emit(sql, &format.render(table, sql), false)
    }

    pub(super) fn emit(&self, sql: &str, output: &str, direct: bool) -> Result<(), String> {
        if let Some(path) = self
            .log_file
            .as_ref()
            .filter(|_| !direct && !sql.is_empty())
        {
            let entry = format!(
                "{}\n{sql}\n{output}\n\n",
                chrono::Local::now().format("%Y-%m-%dT%H:%M:%S%.6f")
            );
            append(path, &entry)?;
        }
        if let Some(path) = self.output_file.as_ref().filter(|_| !direct) {
            let entry = format!("{sql}\n{output}\n\n");
            append(path, &entry)?;
            return Ok(());
        }
        if output.is_empty() {
            return Ok(());
        }
        let pager = if self.settings.pager_command.is_empty() {
            &self.settings.default_pager
        } else {
            &self.settings.pager_command
        };
        // On Unix, a size lookup can spawn tput if there's no controlling TTY.
        // Measure only when an interactive pager needs to decide if this fits.
        if self.settings.pager != Pager::Off
            && !pager.is_empty()
            && pager != "cat"
            && io::stdout().is_terminal()
            && io::stdin().is_terminal()
            && (self.settings.pager == Pager::Always || output_fills_terminal(output))
            && let Ok(mut child) =
                local_program(pager).and_then(|mut program| program.stdin(Stdio::piped()).spawn())
        {
            if let Some(mut pipe) = child.stdin.take() {
                let _ = writeln!(pipe, "{output}");
            }
            let _ = child.wait();
            return Ok(());
        }
        match writeln!(io::stdout().lock(), "{output}") {
            Err(e) if e.kind() != io::ErrorKind::BrokenPipe => Err(e.to_string()),
            _ => Ok(()),
        }
    }
}

fn output_fills_terminal(output: &str) -> bool {
    crossterm::terminal::size().ok().is_some_and(|(w, h)| {
        let width = usize::from(w).max(1);
        let rows = output.lines().map(|line| {
            unicode_width::UnicodeWidthStr::width(line)
                .max(1)
                .div_ceil(width)
        });
        rows.scan(0usize, |height, line_height| {
            *height += line_height;
            Some(*height)
        })
        .any(|height| height >= usize::from(h))
    })
}
