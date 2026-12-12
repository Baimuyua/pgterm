//! Interactive entry point for hosts that already have a database URL.
//! The standalone binary does not enable this feature.
use super::{ArgMatches, Config, Options, Session, Table, cli, config};
use std::io::{self, IsTerminal};

pub struct Interactive {
    session: Session,
    args: ArgMatches,
}

impl Interactive {
    pub fn connect(url: String) -> Result<Self, String> {
        if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
            return Err("pgterm requires an interactive terminal".into());
        }
        let args = cli::command()
            .try_get_matches_from([cli::ROOT])
            .map_err(|e| e.to_string())?;
        let file = config::filename(None);
        config::ensure(&file).map_err(|e| e.to_string())?;
        let config = Config::load(&file).map_err(|e| e.to_string())?;
        let options = Options {
            database: Some(url),
            keyring: config.boolean("keyring"),
            default_timeout: config.main("connect_timeout").parse().unwrap_or(30),
            ssh_tunnels: config.section("ssh tunnels").to_vec(),
            ..Options::default()
        };
        let limit = cli::integer(&args, "row-limit", Some("PGROWLIMIT"))?;
        let mut session = Session::connect(config, options, &args, limit)?;
        session.capture_result = true;
        Ok(Self { session, args })
    }

    pub fn run(&mut self) -> Result<Option<Table>, String> {
        self.session.return_table = None;
        self.session.interactive(&self.args)?;
        Ok(self.session.return_table.take())
    }
}
