use super::Output;
use pgterm_sql_analysis::lexer::{Kind, tokenize};
use serde_json::Value;
use std::{collections::BTreeMap, sync::LazyLock};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Command {
    pub name: &'static str,
    pub pattern: String,
    pub verbose: bool,
}

struct Entry {
    key: &'static str,
    canonical: &'static str,
    exact_case: bool,
    hidden: bool,
    syntax: &'static str,
    description: &'static str,
}

fn entries() -> impl Iterator<Item = Entry> {
    include_str!("../data/commands.tsv")
        .lines()
        .filter_map(|line| {
            let mut fields = line.split('\t');
            Some(Entry {
                key: fields.next()?,
                canonical: fields.next()?,
                exact_case: fields.next()? == "1",
                hidden: fields.next()? == "1",
                syntax: fields.next()?,
                description: fields.next()?,
            })
        })
}

pub fn commands() -> impl Iterator<Item = (&'static str, &'static str)> {
    entries().map(|entry| (entry.key, entry.description))
}

/// Input is a single statement, after the host's SQL comment/suffix handling.
pub fn parse(sql: &str) -> Option<Command> {
    let sql = sql.trim().trim_end_matches(';').trim_end();
    let (head, pattern) = sql.split_once(' ').unwrap_or((sql, ""));
    let name = head.trim().replace('+', "");
    let canonical = if name == r"\doS" {
        r"\doS"
    } else {
        entries()
            .find(|item| {
                item.key == name || (!item.exact_case && item.key.eq_ignore_ascii_case(&name))
            })?
            .canonical
    };
    Some(Command {
        name: canonical,
        pattern: pattern.trim().to_owned(),
        verbose: head.contains('+'),
    })
}

/// Return the statement to repeat, or an empty string for a bare \watch.
pub fn watch(sql: &str) -> Option<(&str, u64)> {
    let text = sql.trim_end().strip_suffix(';').unwrap_or(sql).trim_end();
    let (query, tail) = text.rsplit_once(r"\watch")?;
    // A trailing command can also look like part of a comment, an unclosed
    // quoted string or a dollar-quoted function definition while editing.
    let tokens = tokenize(text);
    if !tokens
        .iter()
        .any(|t| t.start == query.len() && t.text == r"\watch")
        || tokens
            .iter()
            .take_while(|t| t.start < query.len())
            .any(|t| {
                t.is_unclosed_quote()
                    || (t.kind == Kind::Error && t.text == "\"")
                    || (t.text == "/" && text[t.start..].starts_with("/*"))
            })
    {
        return None;
    }
    let seconds = if tail.is_empty() {
        2
    } else {
        if !tail.starts_with(char::is_whitespace)
            || !tail.trim().chars().all(|c| c.is_ascii_digit())
        {
            return None;
        }
        tail.trim().parse().ok()?
    };
    Some((query.trim_end(), seconds))
}

static TOPICS: LazyLock<Result<BTreeMap<String, Value>, serde_json::Error>> =
    LazyLock::new(|| serde_json::from_str(include_str!("../data/help.json")));

pub fn help(cmd: &Command) -> Result<Output, String> {
    if cmd.name == r"\?" && cmd.pattern.is_empty() {
        return Ok(Output::table(
            &["Command", "Description"],
            entries()
                .filter(|entry| !entry.hidden)
                .map(|entry| vec![entry.syntax.to_owned(), entry.description.to_owned()]),
        ));
    }
    let topics = TOPICS.as_ref().map_err(ToString::to_string)?;
    let name = cmd.pattern.trim().to_uppercase();
    if name.is_empty() {
        let names = topics.keys().cloned().collect::<Vec<_>>();
        return Ok(Output::table(&[], names.chunks(6).map(<[String]>::to_vec)));
    }
    let Some(topic) = topics.get(&name) else {
        return Ok(Output::message(format!(
            "No help available for \"{}\"\nTry \\h with no arguments to see available help.",
            cmd.pattern
        )));
    };
    let mut text = topic["description"].as_str().unwrap_or_default().to_owned();
    if let Some(syntax) = topic["synopsis"].as_str() {
        text.push_str("\nSyntax:\n");
        text.push_str(syntax);
    }
    Ok(Output::message(text))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_dictionary_and_help() {
        assert_eq!(commands().count(), 61);
        assert_eq!(help(&parse(r"\?").unwrap()).unwrap().rows.len(), 50);
        assert_eq!(
            help(&parse(r"\h").unwrap())
                .unwrap()
                .rows
                .iter()
                .map(Vec::len)
                .sum::<usize>(),
            166
        );
        for (key, _) in commands() {
            assert!(parse(key).is_some(), "{key}");
        }
        assert!(
            help(&parse(r"\? select").unwrap())
                .unwrap()
                .status
                .contains("\nSyntax:\n")
        );
        assert!(
            help(&parse(r"\h 中文").unwrap())
                .unwrap()
                .status
                .contains("中文")
        );
    }

    #[test]
    fn parsing_preserves_arguments_and_case_rules() {
        assert_eq!(
            parse(r#"\dt+ "测试".foo*;"#).unwrap(),
            Command {
                name: r"\dt",
                verbose: true,
                pattern: r#""测试".foo*"#.into()
            }
        );
        for (input, command) in [
            (r"\COPY", r"\copy"),
            ("QuIT", "quit"),
            ("EXIT", "quit"),
            ("USE", r"\c"),
            ("Describe", r"\d"),
            (r"\z", r"\dp"),
            (":q", r"\q"),
            (r"\list+", r"\l"),
        ] {
            assert_eq!(parse(input).unwrap().name, command);
        }
        for input in ["Use test", r"\Q", r"\unknown", "SELECT 42"] {
            assert!(parse(input).is_none());
        }
    }

    #[test]
    fn repeated_query() {
        assert_eq!(watch("SELECT 1\n\\watch 05; "), Some(("SELECT 1", 5)));
        assert_eq!(watch(r"\watch"), Some(("", 2)));
        assert_eq!(
            watch(r"SELECT $$\watch$$ \watch 3"),
            Some((r"SELECT $$\watch$$", 3))
        );
        for sql in [
            r"\watch5",
            r"\watch -1",
            r"\watch 1.5",
            r"SELECT '\watch'",
            r"SELECT 1 -- \watch",
            r"SELECT 'test \watch 1",
            r"SELECT $$ \watch 1",
            r"SELECT $body$ \watch",
            r"SELECT $body$\watch$body$",
            r"SELECT /* x \watch",
        ] {
            assert_eq!(watch(sql), None);
        }
    }
}
