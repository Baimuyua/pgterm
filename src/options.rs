//! pgcli.main:cli option definitions, shared between clap and the Click-compatible help renderer.
use Kind::{File, Flag, Integer, Text};

#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    Flag,
    Integer,
    Text,
    File,
}

pub const OPTIONS: &[(&str, Option<char>, Kind, &str)] = &[
    (
        "host",
        Some('h'),
        Text,
        "Host address of the postgres database.",
    ),
    (
        "port",
        Some('p'),
        Integer,
        "Port number at which the postgres instance is listening.",
    ),
    (
        "username",
        Some('U'),
        Text,
        "Username to connect to the postgres database.",
    ),
    (
        "user",
        Some('u'),
        Text,
        "Username to connect to the postgres database.",
    ),
    (
        "timeout",
        None,
        Integer,
        "Seconds to wait for a connection before giving up (0 waits forever). Overrides the connection string and $PGCONNECT_TIMEOUT.",
    ),
    ("password", Some('W'), Flag, "Force password prompt."),
    ("no-password", Some('w'), Flag, "Never prompt for password."),
    (
        "single-connection",
        None,
        Flag,
        "Do not use a separate connection for completions.",
    ),
    (
        "version",
        Some('v'),
        Flag,
        concat!("Version of ", env!("CARGO_PKG_NAME"), "."),
    ),
    ("dbname", Some('d'), Text, "database name to connect to."),
    ("pgclirc", None, File, "Location of pgclirc file."),
    (
        "dsn",
        Some('D'),
        Text,
        "Use DSN configured into the [alias_dsn] section of pgclirc file.",
    ),
    (
        "list-dsn",
        None,
        Flag,
        "list of DSN configured into the [alias_dsn] section of pgclirc file.",
    ),
    (
        "row-limit",
        None,
        Integer,
        "Set threshold for row limit prompt. Use 0 to disable prompt.",
    ),
    (
        "application-name",
        None,
        Text,
        "Application name for the connection.",
    ),
    (
        "less-chatty",
        None,
        Flag,
        "Skip intro on startup and goodbye on exit.",
    ),
    (
        "tuples-only",
        Some('t'),
        Flag,
        "Print rows only: no column headers, no status footer and no timing, like psql.",
    ),
    (
        "prompt",
        None,
        Text,
        "Prompt format (Default: \"\\u@\\h:\\d> \").",
    ),
    (
        "prompt-dsn",
        None,
        Text,
        "Prompt format for connections using DSN aliases (Default: \"\\u@\\h:\\d> \").",
    ),
    (
        "list",
        Some('l'),
        Flag,
        "list available databases, then exit.",
    ),
    (
        "ping",
        None,
        Flag,
        "Check database connectivity, then exit.",
    ),
    (
        "auto-vertical-output",
        None,
        Flag,
        "Automatically switch to vertical output mode if the result is wider than the terminal width.",
    ),
    (
        "warn",
        None,
        Text,
        "Warn before running a destructive query.",
    ),
    (
        "ssh-tunnel",
        None,
        Text,
        "Open an SSH tunnel to the given address and connect to the database from it.",
    ),
    (
        "log-file",
        None,
        Text,
        "Write all queries & output into a file, in addition to the normal output destination.",
    ),
    (
        "init-command",
        None,
        Text,
        "SQL statement to execute after connecting.",
    ),
    (
        "command",
        Some('c'),
        Text,
        "run command (SQL or internal) and exit. Multiple -c options are allowed.",
    ),
    (
        "yes",
        Some('y'),
        Flag,
        "Force destructive commands without confirmation prompt.",
    ),
    (
        "file",
        Some('f'),
        File,
        "execute commands from file, then exit. Multiple -f options are allowed.",
    ),
    ("help", None, Flag, "Show this message and exit."),
];
