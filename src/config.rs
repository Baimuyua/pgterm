//! Ordered pgclirc sections, defaults and user overrides.
use std::{
    env, fs, io,
    path::{Path, PathBuf},
};

const DEFAULT_CONFIG: &str = include_str!("../assets/pgclirc");

#[derive(Clone, Debug, Default)]
pub struct Config {
    sections: Vec<(String, Vec<(String, String)>)>,
    pub file: PathBuf,
}

pub fn directory() -> PathBuf {
    let root = env::var_os("XDG_CONFIG_HOME")
        .filter(|p| !p.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| home().join(".config"));
    // Keep the existing configuration, casing and history together. A fresh
    // installation or an explicitly created pgterm directory uses the new name.
    let current = root.join(crate::cli::ROOT);
    let legacy = root.join("pgcli");
    if !current.exists() && legacy.is_dir() {
        legacy
    } else {
        current
    }
}

pub fn home() -> PathBuf {
    env::var_os("HOME").map_or_else(|| PathBuf::from("."), PathBuf::from)
}

pub fn expand(path: &str) -> PathBuf {
    if path == "~" {
        home()
    } else if let Some(rest) = path.strip_prefix("~/") {
        home().join(rest)
    } else {
        PathBuf::from(path)
    }
}

pub fn filename(option: Option<&str>) -> PathBuf {
    option
        .filter(|s| !s.is_empty())
        .map(expand)
        .or_else(|| {
            ["PGTERMRC", "PGCLIRC"]
                .into_iter()
                .filter_map(|name| env::var(name).ok())
                .find(|s| !s.is_empty())
                .map(|s| expand(&s))
        })
        .unwrap_or_else(|| directory().join("config"))
}

pub fn ensure(path: &Path) -> io::Result<()> {
    if path.exists() {
        return Ok(());
    }
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent)?;
    }
    let legacy = home().join(".pgclirc");
    if path == directory().join("config") && legacy.is_file() {
        fs::rename(&legacy, path)?;
        println!(
            "Config file (~/.pgclirc) moved to new location {}",
            path.display()
        );
        return Ok(());
    }
    use std::io::Write;
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    match options.open(path) {
        Ok(mut file) => file.write_all(DEFAULT_CONFIG.as_bytes()),
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Ok(()),
        Err(e) => Err(e),
    }
}

impl Config {
    pub fn read(path: &Path) -> io::Result<Self> {
        match fs::read_to_string(path) {
            Ok(text) => Self::parse(&text, path),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Self {
                file: path.to_owned(),
                ..Default::default()
            }),
            Err(e) => Err(e),
        }
    }

    pub fn load(path: &Path) -> io::Result<Self> {
        let mut config = Self::parse(DEFAULT_CONFIG, path)?;
        for (section, items) in Self::read(path)?.sections {
            for (name, value) in items {
                config.set(&section, &name, value);
            }
        }
        Ok(config)
    }

    fn parse(text: &str, path: &Path) -> io::Result<Self> {
        let mut config = Self {
            file: path.to_owned(),
            ..Default::default()
        };
        let mut section = String::new();
        let mut lines = text.trim_start_matches('\u{feff}').lines().enumerate();
        while let Some((line_number, line)) = lines.next() {
            let line = line.trim();
            let bad = || {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!(
                        "Invalid configuration at {}:{}",
                        path.display(),
                        line_number + 1
                    ),
                )
            };
            if line.is_empty() || line.starts_with(['#', ';']) {
                continue;
            }
            if let Some(name) = line.strip_prefix('[').and_then(|s| s.split_once(']')) {
                section = name.0.trim().to_owned();
                if section.is_empty() || config.sections.iter().any(|(key, _)| key == &section) {
                    return Err(bad());
                }
                config.sections.push((section.clone(), Vec::new()));
                continue;
            }
            let (name, raw) = line.split_once('=').ok_or_else(bad)?;
            let name = unquote(name.trim());
            if name.is_empty() || config.get(&section, name).is_some() {
                return Err(bad());
            }
            let raw = raw.trim_start();
            let value = if let Some((marker, mut part)) = ["\"\"\"", "'''"]
                .into_iter()
                .find_map(|marker| raw.strip_prefix(marker).map(|part| (marker, part)))
            {
                let mut value = String::new();
                loop {
                    if let Some((end, _)) = part.split_once(marker) {
                        value.push_str(end);
                        break value;
                    }
                    value.push_str(part);
                    value.push('\n');
                    part = lines.next().ok_or_else(bad)?.1;
                }
            } else {
                unquote(strip_comment(raw).trim()).to_owned()
            };
            config.set(&section, name, value);
        }
        Ok(config)
    }

    pub fn section(&self, section: &str) -> &[(String, String)] {
        self.sections
            .iter()
            .find(|(name, _)| name == section)
            .map_or(&[], |(_, values)| values.as_slice())
    }

    pub fn get(&self, section: &str, key: &str) -> Option<&str> {
        self.section(section)
            .iter()
            .find(|(name, _)| name == key)
            .map(|(_, value)| value.as_str())
    }

    pub fn main(&self, key: &str) -> &str {
        self.get("main", key).unwrap_or("")
    }

    pub fn boolean(&self, key: &str) -> bool {
        matches!(
            self.main(key).to_ascii_lowercase().as_str(),
            "true" | "yes" | "on" | "1"
        )
    }

    pub fn set(&mut self, section: &str, name: &str, value: String) {
        let index = self
            .sections
            .iter()
            .position(|(key, _)| key == section)
            .unwrap_or_else(|| {
                self.sections.push((section.to_owned(), Vec::new()));
                self.sections.len() - 1
            });
        let values = &mut self.sections[index].1;
        if let Some((_, old)) = values.iter_mut().find(|(key, _)| key == name) {
            *old = value;
        } else {
            values.push((name.to_owned(), value));
        }
    }

    pub fn remove(&mut self, section: &str, name: &str) -> bool {
        self.sections
            .iter_mut()
            .find(|(key, _)| key == section)
            .is_some_and(|(_, items)| {
                let old = items.len();
                items.retain(|(key, _)| key != name);
                old != items.len()
            })
    }

    pub fn save_section(&self, section: &str) -> io::Result<()> {
        let previous = fs::read_to_string(&self.file).or_else(|e| {
            if e.kind() == io::ErrorKind::NotFound {
                Ok(String::new())
            } else {
                Err(e)
            }
        })?;
        Self::parse(&previous, &self.file)?;
        let mut replacement = format!("[{section}]\n");
        for (name, value) in self.section(section) {
            // Always quote saved SQL so commas and comments round-trip.
            let quote = if value.contains("\"\"\"") {
                "'''"
            } else {
                "\"\"\""
            };
            if value.contains(quote) {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "Value contains both triple-quote delimiters",
                ));
            }
            replacement.push_str(&format!("{name} = {quote}{value}{quote}\n"));
        }
        replacement.push('\n');
        let mut contents = previous;
        if let Some(range) = section_span(&contents, section) {
            contents.replace_range(range, &replacement);
        } else {
            if !contents.is_empty() && !contents.ends_with('\n') {
                contents.push('\n');
            }
            contents.push_str(&replacement);
        }
        if let Some(parent) = self.file.parent().filter(|p| !p.as_os_str().is_empty()) {
            fs::create_dir_all(parent)?;
        }
        // Rename in the same directory so readers never see a partly written config.
        let tmp = self
            .file
            .with_extension(format!("pgterm-{}.tmp", std::process::id()));
        let mut options = fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        use std::io::Write;
        let mut file = options.open(&tmp)?;
        let result = file
            .write_all(contents.as_bytes())
            .and_then(|_| file.sync_all())
            .and_then(|_| fs::rename(&tmp, &self.file));
        if result.is_err() {
            let _ = fs::remove_file(tmp);
        }
        result
    }
}

fn section_span(text: &str, wanted: &str) -> Option<std::ops::Range<usize>> {
    let mut start = None;
    let mut offset = 0;
    let mut quote = None;
    for line in text.split_inclusive('\n') {
        let trimmed = line.trim();
        if let Some(marker) = quote {
            if trimmed.contains(marker) {
                quote = None;
            }
        } else if let Some((section, _)) = trimmed.strip_prefix('[').and_then(|t| t.split_once(']'))
        {
            if let Some(start) = start {
                return Some(start..offset);
            }
            if section.trim() == wanted {
                start = Some(offset);
            }
        } else if let Some((_, value)) = trimmed.split_once('=') {
            for marker in ["'''", "\"\"\""] {
                if let Some(rest) = value.trim_start().strip_prefix(marker)
                    && !rest.contains(marker)
                {
                    quote = Some(marker);
                    break;
                }
            }
        }
        offset += line.len();
    }
    start.map(|start| start..offset)
}

pub fn list(value: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut start = 0;
    let mut quote = None;
    for (offset, c) in value.char_indices() {
        if quote == Some(c) {
            quote = None;
        } else if quote.is_none() && matches!(c, '\'' | '"') {
            quote = Some(c);
        } else if quote.is_none() && c == ',' {
            parts.push(unquote(value[start..offset].trim()).to_owned());
            start = offset + 1;
        }
    }
    let final_part = unquote(value[start..].trim());
    if !final_part.is_empty() {
        parts.push(final_part.to_owned());
    }
    parts
}

fn strip_comment(value: &str) -> &str {
    let mut quote = None;
    for (offset, c) in value.char_indices() {
        if quote == Some(c) {
            quote = None;
        } else if quote.is_none() {
            match c {
                '\'' | '"' => quote = Some(c),
                '#' if offset == 0 || value[..offset].ends_with(char::is_whitespace) => {
                    return &value[..offset];
                }
                _ => {}
            }
        }
    }
    value
}

fn unquote(text: &str) -> &str {
    for q in ['"', '\''] {
        if let Some(value) = text.strip_prefix(q).and_then(|s| s.strip_suffix(q)) {
            return value;
        }
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aliases_are_ordered_and_duplicate_keys_fail() -> io::Result<()> {
        let path = Path::new("config");
        let cfg = Config::parse(
            "[alias_dsn]\nz = 'postgres://host/db'\n名 = host=localhost # comment",
            path,
        )?;
        assert_eq!(
            cfg.section("alias_dsn"),
            &[
                ("z".into(), "postgres://host/db".into()),
                ("名".into(), "host=localhost".into())
            ]
        );
        assert!(Config::parse("[alias_dsn]\na=1\na=2", path).is_err());
        assert!(Config::parse(DEFAULT_CONFIG, path)?.boolean("smart_completion"));
        Ok(())
    }
}
