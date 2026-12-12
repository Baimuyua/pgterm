//! PostgreSQL OAuth. Only explicitly configured issuers are trusted.
//! Device grant HTTP requests run on demand, never during ordinary login.
use crate::params::Params;
use reqwest::blocking::{Client, RequestBuilder};
use serde_json::Value;
use std::{
    error::Error,
    io::Read,
    thread,
    time::{Duration, Instant},
};
use tokio_postgres::OAuthChallenge;
use url::Url;

const OPENID: &str = "/.well-known/openid-configuration";
const OAUTH: &str = "/.well-known/oauth-authorization-server";

pub(crate) fn challenge(err: &postgres::Error) -> Option<&OAuthChallenge> {
    let mut source = err.source();
    while let Some(e) = source {
        if let Some(c) = e.downcast_ref::<OAuthChallenge>() {
            return Some(c);
        }
        source = e.source();
    }
    None
}

fn https(raw: &str) -> Result<Url, String> {
    let url = Url::parse(raw).map_err(|_| "Invalid OAuth endpoint")?;
    if url.scheme() != "https"
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
        || raw.chars().any(char::is_control)
    {
        return Err("OAuth requires an HTTPS URL without credentials or fragments".into());
    }
    Ok(url)
}

fn discovery_issuer(raw: &str) -> Result<String, String> {
    let url = https(raw)?;
    if url.query().is_some() {
        return Err("Unexpected OAuth discovery URL query".into());
    }
    // OAuth issuer identifiers are compared byte-for-byte. In particular,
    // normalizing a port or lowercasing a host changes the issuer.
    let (authority, tail) = raw
        .strip_prefix("https://")
        .and_then(|v| v.split_once('/'))
        .ok_or("Invalid OAuth discovery URL")?;
    let path = &raw[raw.len() - tail.len() - 1..];
    if path != url.path() || authority.contains('\\') {
        return Err("Non-canonical OAuth discovery URL".into());
    }
    let issuer_path = path
        .strip_prefix(OAUTH)
        .or_else(|| path.strip_suffix(OPENID))
        .or_else(|| path.strip_prefix(OPENID))
        .filter(|path| path.is_empty() || path.starts_with('/'))
        .ok_or("Unexpected OAuth metadata endpoint")?;
    Ok(format!("https://{authority}{issuer_path}"))
}

pub(crate) fn prepare(params: &mut Params) -> Result<bool, String> {
    if !params.keys().any(|k| k.starts_with("oauth_")) {
        return Ok(false);
    }
    if params.get("sslmode").is_none_or(|v| v != "verify-full") {
        return Err("OAuth requires sslmode=verify-full".into());
    }
    if params.contains_key("oauth_token") {
        return Ok(true);
    }
    let issuer = params
        .get("oauth_issuer")
        .ok_or("OAuth requires oauth_issuer")?;
    if https(issuer)?.query().is_some() {
        return Err("OAuth issuer may not contain a query".into());
    }
    if params.get("oauth_client_id").is_none_or(String::is_empty) {
        return Err("OAuth requires oauth_client_id".into());
    }
    if issuer.contains("/.well-known/") {
        authorize(params, None)?;
    }
    Ok(true)
}

fn field<'a>(doc: &'a Value, key: &str) -> Result<&'a str, String> {
    doc.get(key)
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty() && !s.chars().any(char::is_control))
        .ok_or_else(|| format!("Missing or invalid OAuth {key}"))
}

fn json(request: RequestBuilder, allow_pending: bool) -> Result<Value, String> {
    let response = request.send().map_err(|_| "OAuth HTTPS request failed")?;
    if !(response.status().is_success() || allow_pending && response.status().as_u16() == 400) {
        return Err(format!("OAuth endpoint returned {}", response.status()));
    }
    let success = response.status().is_success();
    let data: Value =
        serde_json::from_reader(response.take(1_048_576)).map_err(|_| "Invalid OAuth response")?;
    if !success && data.get("error").is_none() {
        return Err("OAuth authorization failed".into());
    }
    Ok(data)
}

fn form<'a>(
    client: &Client,
    url: &Url,
    params: &'a Params,
    mut fields: Vec<(&str, &'a str)>,
) -> RequestBuilder {
    let request = client.post(url.clone());
    let id = &params["oauth_client_id"];
    if let Some(secret) = params.get("oauth_client_secret").filter(|s| !s.is_empty()) {
        let encode =
            |s: &str| url::form_urlencoded::byte_serialize(s.as_bytes()).collect::<String>();
        request
            .basic_auth(encode(id), Some(encode(secret)))
            .form(&fields)
    } else {
        fields.push(("client_id", id));
        request.form(&fields)
    }
}

fn checked_discovery<'a>(
    issuer: &'a str,
    challenge: Option<&'a OAuthChallenge>,
) -> Result<(&'a str, String), String> {
    let discovery = challenge.map_or(issuer, |c| c.discovery.as_str());
    let expected = discovery_issuer(discovery)?;
    if challenge.is_some() && issuer != expected {
        return Err("OAuth discovery does not match oauth_issuer".into());
    }
    Ok((discovery, expected))
}

pub(crate) fn authorize(
    params: &mut Params,
    challenge: Option<&OAuthChallenge>,
) -> Result<(), String> {
    let (discovery, expected) = checked_discovery(&params["oauth_issuer"], challenge)?;
    let client = Client::builder()
        .https_only(true)
        .timeout(Duration::from_secs(30))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|_| "Cannot initialize OAuth HTTPS")?;
    let metadata = json(client.get(discovery), false)?;
    if field(&metadata, "issuer")? != expected {
        return Err("OAuth metadata issuer mismatch".into());
    }
    let device = https(field(&metadata, "device_authorization_endpoint")?)?;
    let token = https(field(&metadata, "token_endpoint")?)?;
    let scope = params
        .get("oauth_scope")
        .map(String::as_str)
        .or_else(|| challenge.and_then(|c| c.scope.as_deref()));
    let fields = scope.map_or_else(Vec::new, |scope| vec![("scope", scope)]);
    let grant = json(form(&client, &device, params, fields), false)?;
    let verify = https(field(&grant, "verification_uri")?)?;
    let user = field(&grant, "user_code")?;
    let code = field(&grant, "device_code")?;
    let expires = grant["expires_in"]
        .as_u64()
        .filter(|s| *s > 0)
        .ok_or("Invalid OAuth expiration")?;
    let start = Instant::now();
    let mut interval = grant["interval"].as_u64().unwrap_or(5).max(1);
    eprintln!("Open {verify} and enter code {user}.");
    while start.elapsed().as_secs().saturating_add(interval) < expires {
        thread::sleep(Duration::from_secs(interval));
        let response = json(
            form(
                &client,
                &token,
                params,
                vec![
                    ("grant_type", "urn:ietf:params:oauth:grant-type:device_code"),
                    ("device_code", code),
                ],
            ),
            true,
        )?;
        match response.get("error").and_then(Value::as_str) {
            Some("authorization_pending") => continue,
            Some("slow_down") => interval = interval.saturating_add(5),
            Some(_) => return Err("OAuth device authorization denied or expired".into()),
            None => {
                if !field(&response, "token_type")?.eq_ignore_ascii_case("bearer") {
                    return Err("OAuth did not return a bearer token".into());
                }
                params.insert(
                    "oauth_token".into(),
                    field(&response, "access_token")?.into(),
                );
                params.remove("oauth_client_secret");
                return Ok(());
            }
        }
    }
    Err("OAuth device code expired".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn verifies_discovery_before_connecting_to_the_issuer() {
        for url in [
            "https://issuer.test/.well-known/oauth-authorization-server/tenant",
            "https://issuer.test/tenant/.well-known/openid-configuration",
        ] {
            assert_eq!(discovery_issuer(url).unwrap(), "https://issuer.test/tenant");
        }
        let challenge = OAuthChallenge {
            discovery: "https://other.test/.well-known/openid-configuration".into(),
            scope: None,
        };
        assert!(checked_discovery("https://issuer.test", Some(&challenge)).is_err());
        for url in [
            "http://issuer.test",
            "https://user@issuer.test",
            "https://issuer.test/#bad",
            "https://issuer.test\n",
        ] {
            assert!(https(url).is_err());
        }
    }
    #[test]
    fn explicit_tokens_cannot_fall_back_to_unverified_connections() {
        let mut p = Params::from([("oauth_token".into(), "not-a-real-token".into())]);
        assert!(prepare(&mut p).is_err());
        p.insert("sslmode".into(), "verify-full".into());
        assert!(prepare(&mut p).unwrap());
    }
}
