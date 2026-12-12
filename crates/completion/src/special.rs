use crate::{
    names::unquote,
    objects::Usage,
    rank::{Item, Matches},
};
use pgterm_terminal::Candidate;
use std::{
    env, fs,
    path::{Path, PathBuf},
};

fn paths(arg: &str, cursor: usize, dirs_only: bool) -> Vec<Candidate> {
    let (base, partial) = arg.rsplit_once('/').map_or((".", arg), |(dir, part)| {
        (if dir.is_empty() { "/" } else { dir }, part)
    });
    let path = if base == "~" || base.starts_with("~/") {
        let Some(home) = env::var_os("HOME") else {
            return Vec::new();
        };
        PathBuf::from(home).join(base.trim_start_matches('~').trim_start_matches('/'))
    } else {
        Path::new(base).to_path_buf()
    };
    let Ok(entries) = fs::read_dir(path) else {
        return Vec::new();
    };
    let mut result: Vec<_> = entries
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            let rest = name.strip_prefix(partial)?;
            let directory = entry.path().is_dir();
            if dirs_only && !directory {
                return None;
            }
            Some(Candidate {
                replacement: cursor..cursor,
                value: rest.into(),
                display: Some(if directory { format!("{name}/") } else { name }),
                description: None,
            })
        })
        .collect();
    result.sort_by(|a, b| a.value.cmp(&b.value));
    result
}

impl Matches<'_> {
    pub fn commands(&mut self) {
        for (name, desc) in &self.state.commands {
            self.add(Item {
                description: Some(desc.clone()),
                ..Item::new(name, "").strict()
            });
        }
    }
    pub fn databases(&mut self) {
        for db in &self.state.catalog.databases {
            self.add(Item::new(db, "database"))
        }
    }
    pub fn special(&mut self, line: &str, before: &str) -> Option<Vec<Candidate>> {
        let text = before.trim_start();
        let Some((command, arg)) = text.split_once(char::is_whitespace) else {
            self.commands();
            return None;
        };
        let arg = arg.trim_start();
        if command == r"\ns"
            && let Some((_, body)) = arg.split_once(char::is_whitespace)
        {
            return self.sql(&line[before.len() - body.len()..], body);
        }
        let cmd = command.trim_end_matches('+');
        let parent = arg.rsplit_once('.').map(|(s, _)| unquote(s));
        match cmd {
            r"\c" | r"\connect" => self.databases(),
            r"\T" => {
                for format in &self.state.formats {
                    self.add(Item::new(format, "table format"))
                }
            }
            r"\n" | r"\ns" | r"\nd" | r"\nq" => {
                for name in &self.state.named_queries {
                    self.add(Item::new(name, "named query"))
                }
            }
            r"\i" | r"\e" | r"\o" | r"\log-file" | r"\ls" | r"\cd" => {
                return Some(paths(arg, before.len(), cmd == r"\cd"));
            }
            r"\dn" => self.schemas(false),
            r"\d" | r"\dt" | r"\dv" | r"\dT" | r"\df" | r"\sf" => {
                if parent.is_none() {
                    self.schemas(false)
                }
                match cmd {
                    r"\dT" => self.datatypes(parent),
                    r"\df" | r"\sf" => self.functions(parent, Usage::Special, &[]),
                    _ => self.relations(
                        parent,
                        match cmd {
                            r"\dt" => Some(false),
                            r"\dv" => Some(true),
                            _ => None,
                        },
                        None,
                        &[],
                    ),
                }
            }
            _ => {
                self.keywords("");
                self.commands()
            }
        }
        None
    }
}
