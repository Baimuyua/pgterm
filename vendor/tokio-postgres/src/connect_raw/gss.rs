//! PostgreSQL GSSAPI login. This exchange does not change the transport.

use super::StartupStream;
use crate::{Config, Error};
use tokio::io::{AsyncRead, AsyncWrite};

#[cfg(all(feature = "runtime", any(target_os = "macos", target_os = "linux")))]
mod kerberos;

pub(super) async fn authenticate<S, T>(
    stream: &mut StartupStream<S, T>,
    config: &Config,
    hostname: Option<&str>,
) -> Result<(), Error>
where
    S: AsyncRead + AsyncWrite + Unpin,
    T: AsyncRead + AsyncWrite + Unpin,
{
    let name = service_name(config, hostname)?;
    #[cfg(all(feature = "runtime", any(target_os = "macos", target_os = "linux")))]
    {
        exchange(stream, kerberos::initiator(name)).await
    }
    #[cfg(not(all(feature = "runtime", any(target_os = "macos", target_os = "linux"))))]
    {
        let _ = (stream, name);
        Err(Error::authentication(
            "GSSAPI requires the Tokio runtime on Linux or macOS".into(),
        ))
    }
}

fn service_name(config: &Config, hostname: Option<&str>) -> Result<String, Error> {
    let host = hostname
        .filter(|s| !s.is_empty() && !s.contains(['@', '/', '\\', '\0']))
        .ok_or_else(|| Error::config("GSSAPI requires a database hostname".into()))?;
    let service = config.krbsrvname.as_deref().unwrap_or("postgres");
    Ok(format!("{service}@{host}"))
}

#[test]
fn service_target_uses_selected_hostname_and_not_hostaddr() {
    let config: Config = "host=a,b hostaddr=127.0.0.1,127.0.0.2 krbsrvname=POSTGRES"
        .parse()
        .unwrap();
    assert_eq!(service_name(&config, Some("b")).unwrap(), "POSTGRES@b");
    assert_eq!(
        service_name(&Config::new(), Some("db.example")).unwrap(),
        "postgres@db.example"
    );
    for invalid in [None, Some(""), Some("/tmp"), Some("a@b")] {
        assert!(service_name(&config, invalid).is_err());
    }
}

#[cfg(feature = "runtime")]
pub(super) struct Step {
    pub(super) token: Option<Vec<u8>>,
    pub(super) complete: bool,
}

#[cfg(feature = "runtime")]
pub(super) async fn exchange<S, T, F>(
    stream: &mut StartupStream<S, T>,
    mut step: F,
) -> Result<(), Error>
where
    S: AsyncRead + AsyncWrite + Unpin,
    T: AsyncRead + AsyncWrite + Unpin,
    F: FnMut(Option<&[u8]>) -> Result<Step, Error> + Send + 'static,
{
    use futures_util::TryStreamExt;
    use postgres_protocol::message::backend::Message;

    let runtime = tokio::runtime::Handle::try_current()
        .map_err(|_| Error::config("GSSAPI requires a Tokio runtime".into()))?;
    let mut challenge: Option<Vec<u8>> = None;
    loop {
        // A GSSAPI call can perform blocking DNS and KDC I/O. Keep the context
        // owned by one worker at a time and await network frames separately.
        let (next_step, reply) = runtime
            .spawn_blocking(move || {
                let reply = step(challenge.as_deref());
                (step, reply)
            })
            .await
            .map_err(|_| Error::authentication("GSSAPI worker failed".into()))?;
        step = next_step;
        let reply = reply?;
        if let Some(token) = reply.token {
            super::send_auth_response(stream, &token).await?;
        }
        if reply.complete {
            return Ok(());
        }
        challenge = match stream.try_next().await.map_err(Error::io)? {
            Some(Message::AuthenticationGssContinue(body)) => Some(body.data().to_vec()),
            Some(Message::ErrorResponse(body)) => return Err(Error::db(body)),
            Some(Message::AuthenticationOk) => {
                return Err(Error::authentication("incomplete GSSAPI handshake".into()));
            }
            Some(_) => return Err(Error::unexpected_message()),
            None => return Err(Error::closed()),
        };
    }
}
