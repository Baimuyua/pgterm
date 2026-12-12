use super::{Config, Error, InvalidValue};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AuthMethod {
    None,
    Password,
    Md5,
    Gss,
    Sspi,
    Scram,
    OAuth,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct RequireAuth {
    negated: bool,
    methods: Vec<AuthMethod>,
}

impl RequireAuth {
    fn parse(value: &str) -> Result<Self, Error> {
        let invalid = || Error::config_parse(Box::new(InvalidValue("require_auth")));
        let negated = value.starts_with('!');
        let mut methods = Vec::new();
        for item in value.split(',') {
            let name = if negated {
                item.strip_prefix('!').ok_or_else(invalid)?
            } else {
                item
            };
            let method = match name {
                "none" => AuthMethod::None,
                "password" => AuthMethod::Password,
                "md5" => AuthMethod::Md5,
                "gss" => AuthMethod::Gss,
                "sspi" => AuthMethod::Sspi,
                "scram-sha-256" => AuthMethod::Scram,
                "oauth" => AuthMethod::OAuth,
                _ => return Err(invalid()),
            };
            if methods.contains(&method) {
                return Err(invalid());
            }
            methods.push(method);
        }
        Ok(Self { negated, methods })
    }
}

impl Config {
    /// Sets a pre-issued OAuth access token. Only OAUTHBEARER over TLS will be accepted.
    /// The supplied TLS connector must verify the identity of the database server.
    pub fn oauth_token(&mut self, token: &str) -> Result<&mut Self, Error> {
        // RFC 6750 section 2.1. In particular, a token cannot add SASL fields.
        let data = token.trim_end_matches('=');
        if self.oauth_discovery
            || data.is_empty()
            || !data.bytes().all(|b| {
                b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~' | b'+' | b'/')
            })
        {
            return Err(Error::config_parse(Box::new(InvalidValue("oauth_token"))));
        }
        self.oauth_token = Some(token.into());
        Ok(self)
    }

    /// Requests OAuth discovery instead of logging in. A completed discovery
    /// exchange returns an error whose source is a [`crate::OAuthChallenge`].
    pub fn oauth_discovery(&mut self, enabled: bool) -> Result<&mut Self, Error> {
        if enabled && self.oauth_token.is_some() {
            return Err(Error::config_parse(Box::new(InvalidValue(
                "oauth_discovery",
            ))));
        }
        self.oauth_discovery = enabled;
        Ok(self)
    }

    pub(crate) fn uses_oauth(&self) -> bool {
        self.oauth_discovery || self.oauth_token.is_some()
    }

    /// Sets the Kerberos service component of the host-based GSSAPI target name.
    pub fn krbsrvname(&mut self, service: &str) -> Result<&mut Self, Error> {
        if service.is_empty() || service.contains(['@', '/', '\\', '\0']) {
            return Err(Error::config_parse(Box::new(InvalidValue("krbsrvname"))));
        }
        self.krbsrvname = Some(service.to_owned());
        Ok(self)
    }

    /// Restricts the allowed server authentication requests using libpq require_auth syntax.
    pub fn require_auth(&mut self, value: &str) -> Result<&mut Self, Error> {
        self.require_auth = Some(RequireAuth::parse(value)?);
        Ok(self)
    }

    pub(crate) fn check_auth(&self, method: AuthMethod) -> Result<(), Error> {
        if self.uses_oauth() && method != AuthMethod::OAuth {
            return Err(Error::authentication(
                "OAuth requires OAUTHBEARER authentication".into(),
            ));
        }
        if self
            .require_auth
            .as_ref()
            .is_some_and(|policy| policy.methods.contains(&method) == policy.negated)
        {
            return Err(Error::authentication(
                "server authentication method rejected by require_auth".into(),
            ));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_invalid_auth_lists_and_service_names() {
        for value in [
            "gss,!oauth",
            "!none,password",
            "trust",
            "gss,gss",
            "oauth,",
            "",
        ] {
            assert!(Config::new().require_auth(value).is_err());
        }
        for value in ["", "postgres@server", "postgres/other", "post\0gres"] {
            assert!(Config::new().krbsrvname(value).is_err());
        }
    }

    #[test]
    fn token_and_discovery_are_mutually_exclusive() {
        for dsn in [
            "oauth_discovery=1 oauth_token=secret",
            "oauth_token=secret oauth_discovery=1",
            "oauth_discovery=2",
        ] {
            let error = dsn.parse::<Config>().unwrap_err();
            assert!(!format!("{error:?}").contains("secret"));
        }
        assert!(
            "oauth_discovery=0 oauth_token=secret"
                .parse::<Config>()
                .is_ok()
        );
    }

    #[test]
    fn bearer_token_cannot_inject_fields_or_leak_into_debug_output() {
        for value in [
            "",
            "==",
            "a=b",
            "secret\x01host=bad",
            "Bearer secret",
            "a\n",
        ] {
            let error = Config::new().oauth_token(value).unwrap_err();
            assert!(!format!("{error:?}").contains("secret"));
        }
        let config: Config = "postgresql://alice:secret-pw@db/?oauth_token=secret-token%2B%2F%3D"
            .parse()
            .unwrap();
        assert_eq!(config.oauth_token.as_deref(), Some("secret-token+/="));
        assert_eq!(config.get_password(), Some(&b"secret-pw"[..]));
        assert!(!format!("{config:?}").contains("secret"));
    }
}
