use crate::style::configured_style;
use chrono::Local;
use nu_ansi_term::Style;
use reedline::{DefaultHinter, Hinter, History};
use std::{
    fs::{File, OpenOptions},
    io::{self, BufRead, BufReader, Write},
    ops::Range,
    path::Path,
};

/// Return offsets into the original SQL, even when lowercasing a character
/// changes its UTF-8 length. Avoid allocating a copy of each history entry.
pub(crate) fn find_ignoring_case(line: &str, query: &str) -> Option<Range<usize>> {
    fn same(a: char, b: char) -> bool {
        if a.is_ascii() && b.is_ascii() {
            a.eq_ignore_ascii_case(&b)
        } else {
            a == b || a.to_lowercase().eq(b.to_lowercase())
        }
    }
    let mut chars = query.chars();
    let Some(first) = chars.next() else {
        return Some(0..0);
    };
    line.char_indices().find_map(|(start, ch)| {
        if !same(ch, first) {
            return None;
        }
        let mut rest = line[start + ch.len_utf8()..].chars();
        for wanted in chars.clone() {
            if !same(rest.next()?, wanted) {
                return None;
            }
        }
        Some(start..line.len() - rest.as_str().len())
    })
}

pub(crate) struct HistoryHinter {
    inner: DefaultHinter,
    style: Style,
}

impl HistoryHinter {
    pub(crate) fn new(colors: &[(String, String)]) -> Self {
        Self {
            inner: DefaultHinter::default(),
            style: configured_style(colors, "auto-suggestion", "#666666"),
        }
    }
}

impl Hinter for HistoryHinter {
    fn handle(
        &mut self,
        line: &str,
        pos: usize,
        history: &dyn History,
        color: bool,
        cwd: &str,
    ) -> String {
        let line = if pos == line.len() { line } else { "" };
        let hint = self.inner.handle(line, line.len(), history, false, cwd);
        let visible = hint.split('\n').next().unwrap_or_default();
        if color && !visible.is_empty() {
            self.style.paint(visible).to_string()
        } else {
            visible.to_owned()
        }
    }

    fn complete_hint(&self) -> String {
        self.inner.complete_hint()
    }

    fn next_hint_token(&self) -> String {
        self.inner.next_hint_token()
    }

    fn continues_text_before_cursor(&self) -> bool {
        true
    }
}

/// Read oldest first, the order needed to populate an editor's in-memory history.
pub fn read_history(path: &Path) -> io::Result<Vec<String>> {
    let file = match File::open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e),
    };
    decode(BufReader::new(file))
}

fn decode(mut reader: impl BufRead) -> io::Result<Vec<String>> {
    let mut items = Vec::new();
    let mut current = String::new();
    let mut pending = false;
    let mut line = Vec::new();
    loop {
        line.clear();
        let size = reader.read_until(b'\n', &mut line)?;
        if let Some(content) = line.strip_prefix(b"+") {
            current.push_str(&String::from_utf8_lossy(content));
            pending = true;
        } else if pending {
            // FileHistory drops the final character even for a truncated final line.
            current.pop();
            items.push(std::mem::take(&mut current));
            pending = false;
        }
        if size == 0 {
            return Ok(items);
        }
    }
}

pub fn append_history(path: &Path, sql: &str) -> io::Result<()> {
    let mut options = OpenOptions::new();
    options.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let now = Local::now();
    let mut entry = format!("\n# {}\n", now.format("%Y-%m-%d %H:%M:%S%.6f"));
    for line in sql.split('\n') {
        entry.push('+');
        entry.push_str(line);
        entry.push('\n');
    }
    options.open(path)?.write_all(entry.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;
    use reedline::{FileBackedHistory, HistoryItem, SearchQuery};

    #[test]
    fn reverse_search_matches_case_without_changing_sql_or_hints() {
        let mut history = FileBackedHistory::default().with_substring_search(find_ignoring_case);
        for line in ["SELECT 店名", "show all", "select 'Été'"] {
            history.save(HistoryItem::from_command_line(line)).unwrap();
        }
        let matches = history
            .search(SearchQuery::all_that_contain_rev("SeLeCt".into()))
            .unwrap();
        assert_eq!(matches.len(), 2);
        assert_eq!(matches[0].command_line, "select 'Été'");
        assert_eq!(matches[1].command_line, "SELECT 店名");
        assert_eq!(find_ignoring_case("店 Kelvin", "Kel"), Some(4..9));
        assert_eq!(find_ignoring_case("Été", "éTÉ"), Some(0..5));
        assert_eq!(find_ignoring_case("Été", "e"), None);
        assert_eq!(find_ignoring_case("Été", ""), Some(0..0));
        assert!(
            history
                .search(SearchQuery::last_with_prefix("SELECT '".into(), None))
                .unwrap()
                .is_empty()
        );
    }
    #[test]
    fn historical_files() {
        let src = b"# date\n+\xe4\xb8\xad\n++word\n+\n\n# date\n+\xff\n# ignored\n+abc";
        assert_eq!(decode(&src[..]).unwrap(), ["中\n+word\n", "\u{fffd}", "ab"]);
    }
}
