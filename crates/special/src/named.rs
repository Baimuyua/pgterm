use super::{Command, Output};
use fancy_regex::Regex;

const USAGE: &str = include_str!("../data/named-usage.txt");

/// The host owns persistence and executes SQL through its normal result renderer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NamedAction {
    Display(Output),
    Run { sql: String, title: String },
    Save { name: String, sql: String },
    Delete(String),
    Edit(String),
}

fn message(text: impl Into<String>) -> NamedAction {
    NamedAction::Display(Output::message(text))
}

pub fn named(cmd: &Command, queries: &[(String, String)]) -> Result<NamedAction, String> {
    let p = cmd.pattern.as_str();
    match cmd.name {
        r"\ne" if p.is_empty() => Ok(message(r"Usage: \ne <name>")),
        r"\ne" => Ok(NamedAction::Edit(p.to_owned())),
        r"\nd" if p.is_empty() => Ok(message(format!("Syntax: \\nd name.\n\n{USAGE}"))),
        r"\nd" => Ok(NamedAction::Delete(p.to_owned())),
        r"\ns" => {
            let usage = || format!("Syntax: \\ns name query.\n\n{USAGE}");
            if p.is_empty() {
                return Ok(message(usage()));
            }
            let Some((name, sql)) = p.split_once(' ') else {
                return Ok(message(usage() + "Err: Both name and query are required."));
            };
            Ok(NamedAction::Save {
                name: name.to_owned(),
                sql: sql.to_owned(),
            })
        }
        r"\np" if p.is_empty() => Ok(message(format!("Syntax: \\np name.\n\n{USAGE}"))),
        r"\n" if !p.is_empty() => {
            let args = shlex::split(p).ok_or("No closing quotation")?;
            let (key, args) = args.split_first().ok_or("Bad arguments")?;
            let Some((_, template)) = queries.iter().find(|(name, _)| name == key) else {
                return Ok(message(format!("No named query: {key}")));
            };
            let sql = substitute(template, args).map_err(|why| format!("Bad arguments\n{why}"))?;
            Ok(NamedAction::Run {
                sql,
                title: format!("> {template}"),
            })
        }
        r"\np" | r"\n" => {
            let matcher = Regex::new(p).map_err(|e| e.to_string())?;
            let mut rows = Vec::new();
            for (name, sql) in queries {
                if matcher.is_match(name).map_err(|e| e.to_string())? {
                    rows.push(vec![name.clone(), sql.clone()]);
                }
            }
            let mut out = Output::table(&["Name", "Query"], rows);
            if out.rows.is_empty() {
                out.status = if p.is_empty() {
                    USAGE
                } else {
                    "No match found"
                }
                .to_owned();
            }
            Ok(NamedAction::Display(out))
        }
        _ => Err(format!("Not a named query command: {}", cmd.name)),
    }
}

// As in pgspecial, arguments are literal fragments of user-supplied SQL.
fn substitute(template: &str, args: &[String]) -> Result<String, String> {
    let aggregate = template.contains("$*") || template.contains("$@");
    if !aggregate && !template.contains("$1") {
        return Ok(template.to_owned());
    }
    let mut query = template.to_owned();
    let mut rest = &args[args.len()..];
    for (i, val) in args.iter().enumerate() {
        let key = format!("${}", i + 1);
        if !query.contains(&key) {
            if aggregate {
                rest = &args[i..];
                break;
            }
            return Err(format!(
                "query does not have substitution parameter {key}:\n  {query}"
            ));
        }
        query = query.replace(&key, val);
    }
    if aggregate && rest.is_empty() {
        return Err(format!(
            "missing substitution for $* or $@ in query:\n{query}"
        ));
    }
    if query.contains("$*") {
        query = query.replace("$*", &rest.join(", "));
    } else if query.contains("$@") {
        let quoted = rest
            .iter()
            .map(|arg| format!("'{arg}'"))
            .collect::<Vec<_>>();
        query = query.replace("$@", &quoted.join(", "));
    }
    for (i, _) in query.match_indices('$') {
        let suffix = &query[i + 1..];
        let rest = suffix.trim_start_matches(|ch: char| ch.is_ascii_digit());
        if rest.len() != suffix.len() {
            let id = &suffix[..suffix.len() - rest.len()];
            return Err(format!(
                "missing substitution for ${id} in query:\n  {query}"
            ));
        }
    }
    Ok(query)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse;

    #[test]
    fn arguments_and_regex() {
        let queries = vec![("pick".into(), "select $1 where name in ($@)".into())];
        assert_eq!(
            named(&parse(r#"\n pick id "New York" 北京"#).unwrap(), &queries).unwrap(),
            NamedAction::Run {
                sql: "select id where name in ('New York', '北京')".into(),
                title: "> select $1 where name in ($@)".into()
            }
        );
        assert!(
            named(&parse(r"\n pick id").unwrap(), &queries)
                .unwrap_err()
                .contains("missing substitution")
        );
        assert!(
            matches!(named(&parse(r"\np ^pi").unwrap(), &queries), Ok(NamedAction::Display(out)) if out.rows.len()==1)
        );
    }
}
