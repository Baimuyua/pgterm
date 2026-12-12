//! PostgreSQL OAUTHBEARER discovery and token exchange (RFC 7628).

use super::{StartupStream, send_auth_response, send_sasl_initial};
use crate::maybe_tls_stream::MaybeTlsStream;
use crate::{Config, Error};
use futures_util::TryStreamExt;
use postgres_protocol::message::backend::Message;
use std::fmt;
use tokio::io::{AsyncRead, AsyncWrite};

pub(super) const MECHANISM: &str = "OAUTHBEARER";

/// An untrusted discovery challenge received from the database over TLS.
/// The caller must verify that the URI belongs to the configured issuer before
/// following it, and prefer an explicitly configured scope.
#[derive(Clone)]
pub struct OAuthChallenge {
    /// The server's suggested OAuth discovery document URI.
    pub discovery: String,
    /// The requested scopes, if provided by the server.
    pub scope: Option<String>,
}

impl fmt::Debug for OAuthChallenge {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("OAuthChallenge")
    }
}

impl fmt::Display for OAuthChallenge {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("OAuth discovery challenge received")
    }
}

impl std::error::Error for OAuthChallenge {}

impl OAuthChallenge {
    fn parse(data: &[u8]) -> Result<Self, Error> {
        #[derive(serde::Deserialize)]
        struct Response {
            status: String,
            #[serde(rename = "openid-configuration")]
            discovery: String,
            scope: Option<String>,
        }

        // Avoid reflecting parser details or untrusted challenge fields in errors.
        let invalid = || Error::authentication("invalid OAuth discovery challenge".into());
        if !data.trim_ascii_start().starts_with(b"{") {
            return Err(invalid());
        }
        let response: Response = serde_json::from_slice(data).map_err(|_| invalid())?;
        if response.status != "invalid_token"
            || response.discovery.trim().is_empty()
            || response.discovery.contains(char::is_control)
            || response
                .scope
                .as_deref()
                .is_some_and(|s| s.contains(char::is_control))
        {
            return Err(invalid());
        }
        Ok(Self {
            discovery: response.discovery,
            scope: response.scope,
        })
    }
}

pub(super) async fn authenticate<S, T>(
    stream: &mut StartupStream<S, T>,
    config: &Config,
) -> Result<(), Error>
where
    S: AsyncRead + AsyncWrite + Unpin,
    T: AsyncRead + AsyncWrite + Unpin,
{
    if !matches!(stream.inner.get_ref(), MaybeTlsStream::Tls(_)) {
        return Err(Error::authentication("OAUTHBEARER requires TLS".into()));
    }

    let initial = match config.oauth_token.as_deref() {
        Some(token) => format!("n,,\x01auth=Bearer {token}\x01\x01"),
        None if config.oauth_discovery => "n,,\x01auth=\x01\x01".to_owned(),
        None => {
            return Err(Error::config(
                "OAUTHBEARER requires an explicit oauth_token".into(),
            ));
        }
    };
    send_sasl_initial(stream, MECHANISM, initial.as_bytes()).await?;
    // Do not echo a challenge or an error that may include the bearer token.
    let rejected = || {
        if config.oauth_discovery {
            Error::authentication("OAuth discovery request rejected".into())
        } else {
            Error::authentication("OAuth bearer token rejected".into())
        }
    };
    match stream.try_next().await.map_err(Error::io)? {
        Some(Message::AuthenticationOk) if !config.oauth_discovery => Ok(()),
        Some(Message::AuthenticationSaslContinue(body)) => {
            // RFC 7628 section 3.2.3: acknowledge a failure with the empty set.
            send_auth_response(stream, b"\x01").await?;
            match stream.try_next().await.map_err(Error::io)? {
                Some(Message::ErrorResponse(_)) if config.oauth_discovery => Err(
                    Error::authentication(OAuthChallenge::parse(body.data())?.into()),
                ),
                Some(Message::ErrorResponse(_)) | None => Err(rejected()),
                Some(_) => Err(Error::unexpected_message()),
            }
        }
        Some(Message::ErrorResponse(_)) => Err(rejected()),
        Some(_) => Err(Error::unexpected_message()),
        None => Err(Error::closed()),
    }
}
