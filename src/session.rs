use crate::output::{self, Format, Table};
use crate::{
    cli,
    config::{self, Config},
    execution,
};
use cancel::CancelWorker;
use clap::ArgMatches;
use pgterm_completion::{Catalog, Completer};
use pgterm_connection::{Connection, Options};
use pgterm_special::{Pager, Settings};
use pgterm_sql_analysis::warnings::WarningPolicy;
use pgterm_terminal::ConnectionInfo;
use std::{
    env,
    fs::{self, OpenOptions},
    io::{self, IsTerminal, Read, Write},
    path::{Path, PathBuf},
    process::Command,
};

mod batch;
mod cancel;
mod diagnostics;
#[cfg(feature = "embedded")]
mod embedded;
#[cfg(feature = "embedded")]
pub use embedded::Interactive;
mod display;
mod refresh;
use diagnostics::{Diagnostics, Level};
mod interactive;
mod user_commands;

const INVALID_DSN: &str =
    "Invalid DSNs found in the config file. Please check the \"[alias_dsn]\" section in pgclirc.";

pub fn start(
    args: ArgMatches,
    config_path: PathBuf,
    port: Option<i64>,
    timeout: Option<i64>,
    row_limit: Option<i64>,
) -> Result<u8, String> {
    if args.get_flag("list-dsn") {
        let config = Config::read(&config_path).map_err(|_| INVALID_DSN)?;
        for (key, value) in config.section("alias_dsn") {
            println!("{key} : {value}");
        }
        return Ok(0);
    }
    config::ensure(&config_path).map_err(|e| e.to_string())?;
    let cfg = Config::load(&config_path).map_err(|e| e.to_string())?;
    let alias = cli::value(&args, "dsn")
        .map(str::to_owned)
        .or_else(|| env::var("DSN").ok())
        .filter(|v| !v.is_empty());
    let database_arg = cli::value(&args, "database_arg")
        .map(str::to_owned)
        .or_else(|| env::var("PGDATABASE").ok())
        .filter(|v| !v.is_empty());
    let explicit_db = cli::value(&args, "dbname").filter(|v| !v.is_empty());
    let user = [cli::value(&args, "username"), cli::value(&args, "user")]
        .into_iter()
        .flatten()
        .find(|v| !v.is_empty())
        .map(str::to_owned)
        .or_else(|| explicit_db.and(database_arg.clone()))
        .or_else(|| cli::value(&args, "username_arg").map(str::to_owned));
    let database = match alias.as_ref() {
        Some(name) => Some(cfg.get("alias_dsn", name).ok_or_else(|| format!(
            "Could not find a DSN with alias {name}. Please check the \"[alias_dsn]\" section in pgclirc."
        ))?.to_owned()),
        None => explicit_db.map(str::to_owned).or(database_arg),
    };
    let ping = args.get_flag("ping");
    let list = args.get_flag("list");
    let port = port
        .map(u16::try_from)
        .transpose()
        .map_err(|_| "invalid port number")?;
    let timeout = timeout
        .map(u64::try_from)
        .transpose()
        .map_err(|_| "connection timeout must be non-negative")?;
    let connection = Options {
        host: cli::value(&args, "host").map(str::to_owned),
        database,
        user,
        port,
        timeout,
        application_name: cli::value(&args, "application-name")
            .map(str::to_owned)
            .or_else(|| env::var("PGAPPNAME").ok()),
        default_timeout: cfg.main("connect_timeout").parse().unwrap_or(30),
        listing: list || ping,
        force_password: args.get_flag("password"),
        never_password: args.get_flag("no-password"),
        keyring: cfg.boolean("keyring"),
        dsn_alias: alias,
        ssh_tunnel: cli::value(&args, "ssh-tunnel").map(str::to_owned),
        dsn_ssh_tunnels: cfg.section("dsn ssh tunnels").to_vec(),
        ssh_tunnels: cfg.section("ssh tunnels").to_vec(),
        ..Options::default()
    };
    let mut session = Session::connect(cfg, connection, &args, row_limit)?;
    if list {
        let rows = session.conn.client.query(
            "SELECT d.datname, pg_catalog.pg_get_userbyid(d.datdba), pg_catalog.pg_encoding_to_char(d.encoding), \
             d.datcollate, d.datctype, array_to_string(d.datacl, E'\\n') FROM pg_catalog.pg_database d ORDER BY 1", &[]
        ).map_err(|e| execution::render_error(&e, "", false))?;
        let table = Table {
            title: "List of databases".into(),
            status: format!("SELECT {}", rows.len()),
            headers: [
                "Name",
                "Owner",
                "Encoding",
                "Collate",
                "Ctype",
                "Access privileges",
            ]
            .map(str::to_owned)
            .to_vec(),
            rows: rows
                .into_iter()
                .map(|r| (0..6).map(|i| r.get(i)).collect())
                .collect(),
            ..Table::default()
        };
        session.emit(
            "",
            &Format {
                name: "ascii",
                null: "<null>",
                tuples: false,
                expanded: false,
                terminal_width: None,
                max_field_width: None,
                integer_format: "",
                float_format: "",
                date_formats: &[],
            }
            .render(&table, ""),
            false,
        )?;
    } else if ping {
        session.conn.client.simple_query("SELECT 1").map_err(
            |_| "Could not connect to the database. Please check that the database is running.",
        )?;
        println!("PONG");
    } else if args.contains_id("command") || args.contains_id("file") {
        let mut proceed = true;
        for cmd in cli::values(&args, "command") {
            if session.batch(cmd, false, 0)? != Flow::Continue {
                proceed = false;
                break;
            }
        }
        if proceed {
            for file in cli::values(&args, "file") {
                let sql = fs::read_to_string(file).map_err(|e| e.to_string())?;
                if session.batch(&sql, false, 0)? != Flow::Continue {
                    break;
                }
            }
        }
    } else if io::stdin().is_terminal() {
        session.interactive(&args)?;
    } else {
        let mut sql = String::new();
        io::stdin()
            .read_to_string(&mut sql)
            .map_err(|e| e.to_string())?;
        let _ = session.batch(&sql, false, 0)?;
    }
    Ok(0)
}

#[derive(Debug, PartialEq, Eq)]
enum Flow {
    Edit(String),
    Continue,
    Stop,
    /// Subsequent statements require a session or transaction that no longer exists.
    AbortBatch,
    Quit,
}

struct Session {
    config: Config,
    diagnostics: Diagnostics,
    connection: Options,
    conn: Connection,
    info: ConnectionInfo,
    complete: Completer,
    refresh: refresh::Refresh,
    editing: bool,
    single_connection: bool,
    settings: Settings,
    format: String,
    colors: Option<output::Colors>,
    row_limit: usize,
    output_file: Option<PathBuf>,
    log_file: Option<PathBuf>,
    tuples: bool,
    force: bool,
    explain: bool,
    hide_sql: bool,
    less_chatty: bool,
    warnings: WarningPolicy,
    previous: Option<String>,
    #[cfg(feature = "embedded")]
    return_table: Option<Table>,
    #[cfg(feature = "embedded")]
    capture_result: bool,
    prompt_override: Option<String>,
    cancel: CancelWorker,
}

impl Session {
    fn connect(
        cfg: Config,
        options: Options,
        args: &ArgMatches,
        row_limit: Option<i64>,
    ) -> Result<Self, String> {
        let log = Diagnostics::new(&cfg)?;
        let conn = options
            .connect()
            .inspect_err(|_| log.record(Level::Error, format_args!("Connection failed.")))?;
        log.record(Level::Info, format_args!("Connected."));
        let mut session = Self::new(cfg, options, conn, args, row_limit, log)?;
        session.apply_timezone();
        session.init(cli::value(args, "init-command"))?;
        Ok(session)
    }

    fn new(
        config: Config,
        connection: Options,
        mut conn: Connection,
        args: &ArgMatches,
        row_limit: Option<i64>,
        diagnostics: Diagnostics,
    ) -> Result<Self, String> {
        let mut completion_settings = pgterm_completion::Settings {
            generate_aliases: config.boolean("generate_aliases"),
            search_path_filter: config.boolean("search_path_filter"),
            qualify_columns: config.main("qualify_columns").into(),
            asterisk_column_order: config.main("asterisk_column_order").into(),
            keyword_casing: config.main("keyword_casing").into(),
            ..Default::default()
        };
        if !config.main("alias_map_file").is_empty() {
            completion_settings
                .load_alias_map(&config::expand(config.main("alias_map_file")))
                .map_err(|error| error.to_string())?;
        }
        let casing_path = configured_path(config.main("casing_file"), "casing");
        if config.boolean("generate_casing_file")
            && io::stdin().is_terminal()
            && !conn.database.eq_ignore_ascii_case("pgbouncer")
        {
            if let Some(parent) = casing_path
                .parent()
                .filter(|parent| !parent.as_os_str().is_empty())
            {
                fs::create_dir_all(parent).map_err(|error| error.to_string())?;
            }
            if let Err(error) =
                completion_settings.generate_casing_file(&mut conn.client, &casing_path)
            {
                eprintln!("{error}");
            }
        } else if casing_path.is_file() {
            completion_settings
                .load_casing(&casing_path)
                .map_err(|error| error.to_string())?;
        }
        let complete = Completer::new(Catalog::default(), completion_settings);
        complete.set_commands(
            pgterm_special::commands()
                .map(|(cmd, help)| (cmd.into(), help.into()))
                .collect(),
        );
        complete.set_formats(output::FORMATS.iter().map(|s| (*s).into()).collect());
        complete.set_named_queries(
            config
                .section("named queries")
                .iter()
                .map(|(name, _)| name.clone())
                .collect(),
        );
        let settings = Settings {
            timing: config.boolean("timing"),
            expanded: config.boolean("expand"),
            auto_expand: args.get_flag("auto-vertical-output") || config.boolean("auto_expand"),
            verbose_errors: config.boolean("verbose_errors"),
            quiet: config.boolean("hide_named_query_text"),
            pager: if config.boolean("enable_pager") {
                Pager::Long
            } else {
                Pager::Off
            },
            default_pager: env::var("PAGER").unwrap_or_else(|_| "less".into()),
            pager_command: config.main("pager").to_owned(),
        };
        let preset = cli::value(args, "warn").filter(|v| !v.is_empty());
        let warnings = match preset {
            Some(value) => WarningPolicy::from_cli(value),
            None => WarningPolicy::from_config(&config::list(config.main("destructive_warning"))),
        };
        let log = cli::value(args, "log-file")
            .filter(|s| !s.is_empty())
            .map(config::expand);
        let info = info(&conn, connection.dsn_alias.as_deref());
        let colors = (io::stdout().is_terminal()
            && env::var_os("NO_COLOR").is_none()
            && env::var("TERM").as_deref() != Ok("dumb"))
        .then(|| {
            let color =
                |key| pgterm_terminal::ansi_style(config.get("colors", key).unwrap_or_default());
            output::Colors {
                header: color("output.header"),
                odd: color("output.odd-row"),
                even: color("output.even-row"),
                null: color("output.null"),
            }
        });
        Ok(Self {
            less_chatty: config.boolean("less_chatty") || args.get_flag("less-chatty"),
            single_connection: config.boolean("always_use_single_connection")
                || args.get_flag("single-connection"),
            format: config.main("table_format").into(),
            colors,
            row_limit: row_limit
                .and_then(|n| usize::try_from(n).ok())
                .unwrap_or_else(|| config.main("row_limit").parse().unwrap_or(1000)),
            config,
            diagnostics,
            connection,
            conn,
            info,
            complete,
            refresh: refresh::Refresh::default(),
            editing: false,
            settings,
            output_file: None,
            log_file: log,
            tuples: args.get_flag("tuples-only"),
            force: args.get_flag("yes"),
            explain: false,
            hide_sql: false,
            previous: None,
            #[cfg(feature = "embedded")]
            return_table: None,
            #[cfg(feature = "embedded")]
            capture_result: false,
            prompt_override: None,
            warnings,
            cancel: CancelWorker::new().map_err(|e| e.to_string())?,
        })
    }

    fn apply_timezone(&mut self) {
        if self.virtual_database() || !self.config.boolean("use_local_timezone") {
            return;
        }
        if let Ok(local) = iana_time_zone::get_timezone() {
            let current: Option<String> = self
                .conn
                .client
                .query_one("SHOW TimeZone", &[])
                .ok()
                .map(|row| row.get(0));
            if let Some(current) = current
                && local != current
                && self
                    .conn
                    .client
                    .query_one(
                        "SELECT pg_catalog.set_config('TimeZone', $1, false)",
                        &[&local],
                    )
                    .is_ok()
            {
                println!("Using local time zone {local} (server uses {current})");
                println!(
                    "Use `set time zone <TZ>` to override, or set `use_local_timezone = False` in the config"
                );
            }
        }
    }

    fn init(&mut self, flag: Option<&str>) -> Result<(), String> {
        let mut queries: Vec<String> = self
            .config
            .section("init-commands")
            .iter()
            .flat_map(|(_, value)| config::list(value))
            .collect();
        if let Some(alias) = self.connection.dsn_alias.as_deref()
            && let Some(value) = self.config.get("alias_dsn.init-commands", alias)
        {
            queries.extend(config::list(value));
        }
        queries.extend(
            flag.into_iter()
                .filter(|s| !s.is_empty())
                .map(str::to_owned),
        );
        if !queries.is_empty() {
            println!("Running init commands: {}", queries.join("; "));
            for query in queries {
                execution::query(&mut self.conn.client, &query, &mut self.info.transaction)
                    .map_err(|e| {
                        execution::render_error(&e, &query, self.settings.verbose_errors)
                    })?;
            }
        }
        Ok(())
    }

    fn virtual_database(&self) -> bool {
        self.conn.database.eq_ignore_ascii_case("pgbouncer")
    }

    fn replace_connection(&mut self, connection: Connection) {
        self.refresh.invalidate();
        self.complete.reset_catalog();
        self.info = info(&connection, self.connection.dsn_alias.as_deref());
        self.conn = connection;
        if self.editing {
            self.update_identity();
            self.refresh_catalog();
        }
    }
}

fn info(conn: &Connection, alias: Option<&str>) -> ConnectionInfo {
    ConnectionInfo {
        host: conn.host.clone(),
        user: conn.user.clone(),
        database: conn.database.clone(),
        port: Some(conn.port),
        service: conn.service.clone().unwrap_or_default(),
        dsn_alias: alias.unwrap_or_default().to_owned(),
        ..Default::default()
    }
}

fn configured_path(value: &str, name: &str) -> PathBuf {
    if matches!(value, "" | "default") {
        config::directory().join(name)
    } else {
        config::expand(value)
    }
}

fn open_append(path: &Path) -> Result<fs::File, String> {
    let mut opts = OpenOptions::new();
    opts.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    opts.open(path).map_err(|e| e.to_string())
}

fn local_program(command: &str) -> io::Result<Command> {
    let parts =
        shlex::split(command).ok_or_else(|| io::Error::other("Unclosed quote in command"))?;
    let (program, args) = parts
        .split_first()
        .ok_or_else(|| io::Error::other("Empty command"))?;
    let mut child = Command::new(program);
    child.args(args);
    Ok(child)
}

fn confirm(prompt: &str) -> bool {
    print!("{prompt} [y/N]: ");
    matches!(
        read_line().trim().to_ascii_lowercase().as_str(),
        "y" | "yes"
    )
}

fn read_line() -> String {
    let _ = io::stdout().flush();
    let mut line = String::new();
    let _ = io::stdin().read_line(&mut line);
    line
}
