//! Feed real PostgreSQL frames to the startup codec in memory. The TLS variant
//! models a completed handshake. End-to-end TLS tests live in pgcli-connection.

use super::*;
use crate::OAuthChallenge;
use crate::tls::ChannelBinding;
use std::error::Error as _;
use std::future::Future;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt, DuplexStream, duplex};

const OAUTH: &[u8] = b"OAUTHBEARER\0\0";
const SCRAM: &[u8] = b"SCRAM-SHA-256\0\0";

impl TlsStream for DuplexStream {
    fn channel_binding(&self) -> ChannelBinding {
        ChannelBinding::none()
    }
}

fn run<T>(test: impl Future<Output = T>) -> T {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(async {
            tokio::time::timeout(Duration::from_secs(10), test)
                .await
                .expect("startup exchange timed out")
        })
}

type TestStream = StartupStream<DuplexStream, DuplexStream>;

fn connection(tls: bool) -> (TestStream, DuplexStream) {
    let (client, server) = duplex(4096);
    let stream = if tls {
        MaybeTlsStream::Tls(client)
    } else {
        MaybeTlsStream::Raw(client)
    };
    let client = StartupStream {
        inner: Framed::new(stream, PostgresCodec),
        buf: BackendMessages::empty(),
        delayed: VecDeque::new(),
    };
    (client, server)
}

async fn request(server: &mut DuplexStream, kind: u32, data: &[u8]) {
    server.write_u8(b'R').await.unwrap();
    server.write_u32(8 + data.len() as u32).await.unwrap();
    server.write_u32(kind).await.unwrap();
    server.write_all(data).await.unwrap();
}

async fn reject(server: &mut DuplexStream) {
    let failure = b"SFATAL\0C28000\0Mtest-token\0\0";
    server.write_u8(b'E').await.unwrap();
    server.write_u32(4 + failure.len() as u32).await.unwrap();
    server.write_all(failure).await.unwrap();
}

async fn response(server: &mut DuplexStream) -> Vec<u8> {
    assert_eq!(server.read_u8().await.unwrap(), b'p');
    let size = server.read_u32().await.unwrap() - 4;
    assert!(size < 4096);
    let mut body = vec![0; size as usize];
    server.read_exact(&mut body).await.unwrap();
    body
}

#[test]
fn oauth_success_uses_only_the_token_and_needs_no_sasl_final() {
    run(async {
        let config: Config = "require_auth=oauth password=unrelated oauth_token=A._~+/2=="
            .parse()
            .unwrap();
        let (mut stream, mut server) = connection(true);
        request(&mut server, 10, b"SCRAM-SHA-256\0OAUTHBEARER\0\0").await;
        request(&mut server, 0, b"").await;
        authenticate(&mut stream, &config, "alice", None)
            .await
            .unwrap();
        let mut actual = response(&mut server).await;
        let expected = b"n,,\x01auth=Bearer A._~+/2==\x01\x01";
        assert!(actual.starts_with(b"OAUTHBEARER\0"));
        let data = actual.split_off(b"OAUTHBEARER\0".len());
        assert_eq!(&data[..4], &(expected.len() as u32).to_be_bytes());
        assert_eq!(&data[4..], expected);
    });
}

#[test]
fn oauth_acknowledges_failure_once_and_rejects_a_false_success() {
    run(async {
        let config: Config = "oauth_token=test-token".parse().unwrap();
        for false_success in [false, true] {
            let (mut stream, mut server) = connection(true);
            request(&mut server, 10, OAUTH).await;
            request(
                &mut server,
                11,
                br#"{"status":"invalid_token","detail":"test-token"}"#,
            )
            .await;
            if false_success {
                request(&mut server, 0, b"").await;
            } else {
                reject(&mut server).await;
            }
            let error = authenticate(&mut stream, &config, "alice", None)
                .await
                .unwrap_err();
            assert!(
                error
                    .source()
                    .is_none_or(|source| !source.is::<OAuthChallenge>())
            );
            assert!(!format!("{error:?}").contains("test-token"));
            assert!(response(&mut server).await.starts_with(b"OAUTHBEARER\0"));
            assert_eq!(response(&mut server).await, b"\x01");
            drop(stream);
            assert!(server.read_u8().await.is_err());
        }
    });
}

#[test]
fn explicit_oauth_discovery_returns_only_a_redacted_typed_challenge() {
    run(async {
        let config: Config = "oauth_discovery=1 password=unrelated".parse().unwrap();
        let (mut stream, mut server) = connection(true);
        request(&mut server, 10, b"SCRAM-SHA-256\0OAUTHBEARER\0\0").await;
        request(
            &mut server,
            11,
            br#"{
            "status": "invalid_token",
            "openid-configuration": "https://private.test/.well-known/openid-configuration",
            "scope": "private.read private.write"
        }"#,
        )
        .await;
        reject(&mut server).await;
        let error = authenticate(&mut stream, &config, "alice", None)
            .await
            .unwrap_err();
        let challenge = error
            .source()
            .unwrap()
            .downcast_ref::<OAuthChallenge>()
            .unwrap();
        assert_eq!(
            challenge.discovery,
            "https://private.test/.well-known/openid-configuration"
        );
        assert_eq!(
            challenge.scope.as_deref(),
            Some("private.read private.write")
        );
        let diagnostic = format!("{error} {error:?} {challenge} {challenge:?}");
        assert!(!diagnostic.contains("private"));
        assert!(!diagnostic.contains("test-token"));
        let initial = response(&mut server).await;
        assert_eq!(initial, b"OAUTHBEARER\0\0\0\0\x0bn,,\x01auth=\x01\x01");
        assert_eq!(response(&mut server).await, b"\x01");
    });
}

#[test]
fn oauth_discovery_requires_a_valid_challenge_and_terminal_error() {
    run(async {
        let config: Config = "oauth_discovery=1".parse().unwrap();
        let valid = r#"{"status":"invalid_token","openid-configuration":"https://private.test"}"#;
        for (body, last) in [
            (valid, "ok"),
            (valid, "eof"),
            ("", "ok"),
            ("private", "error"),
            (r#"{"status":"invalid_token"}"#, "error"),
            (
                r#"{"status":"invalid_token","openid-configuration":""}"#,
                "error",
            ),
            (
                r#"{"status":"invalid_token","openid-configuration":"private","scope":3}"#,
                "error",
            ),
            (
                r#"{"status":"other","openid-configuration":"private"}"#,
                "error",
            ),
            (
                r#"{"status":"invalid_token","openid-configuration":"a","openid-configuration":"b"}"#,
                "error",
            ),
        ] {
            let (mut stream, mut server) = connection(true);
            request(&mut server, 10, OAUTH).await;
            if !body.is_empty() {
                request(&mut server, 11, body.as_bytes()).await;
            }
            match last {
                "ok" => request(&mut server, 0, b"").await,
                "error" => reject(&mut server).await,
                _ => server.shutdown().await.unwrap(),
            }
            let error = authenticate(&mut stream, &config, "alice", None)
                .await
                .unwrap_err();
            assert!(
                error
                    .source()
                    .is_none_or(|source| !source.is::<OAuthChallenge>())
            );
            assert!(!format!("{error:?}").contains("private"));
        }
    });
}

#[test]
fn disallowed_or_unsupported_methods_never_send_credentials() {
    run(async {
        for (options, tls, code, data) in [
            ("oauth_discovery=1", false, 10, OAUTH),
            ("oauth_discovery=1 channel_binding=require", true, 10, OAUTH),
            ("oauth_discovery=1 require_auth=!oauth", true, 10, OAUTH),
            ("oauth_discovery=1", true, 0, b""),
            ("oauth_discovery=1 password=secret", true, 3, b""),
            ("oauth_discovery=1 password=secret", true, 10, SCRAM),
            ("oauth_token=test", false, 10, OAUTH),
            ("password=secret", true, 10, OAUTH),
            ("oauth_token=test channel_binding=require", true, 10, OAUTH),
            ("oauth_token=test require_auth=!oauth", true, 10, OAUTH),
            ("oauth_token=test password=secret", true, 10, SCRAM),
            ("oauth_token=test password=secret", true, 3, b""),
            ("oauth_token=test", true, 0, b""),
            ("require_auth=oauth", true, 0, b""),
            ("require_auth=!none", true, 0, b""),
            ("require_auth=gss,oauth password=secret", true, 3, b""),
            (
                "require_auth=!md5,!password password=secret",
                true,
                5,
                b"abcd",
            ),
            ("require_auth=gss password=secret", true, 10, SCRAM),
            ("require_auth=!gss", true, 7, b""),
            ("channel_binding=require", true, 7, b""),
            ("require_auth=gss", false, 7, b""),
        ] {
            let config: Config = options.parse().unwrap();
            let (mut stream, mut server) = connection(tls);
            request(&mut server, code, data).await;
            server.shutdown().await.unwrap();
            assert!(
                authenticate(&mut stream, &config, "alice", None)
                    .await
                    .is_err()
            );
            drop(stream);
            assert!(server.read_u8().await.is_err());
        }
    });
}

#[test]
fn auth_allow_and_deny_lists_preserve_password_and_trust_login() {
    run(async {
        for policy in ["none,password", "!md5,!gss"] {
            let config: Config = format!("require_auth={policy} password=sample")
                .parse()
                .unwrap();
            let (mut stream, mut server) = connection(true);
            request(&mut server, 0, b"").await;
            authenticate(&mut stream, &config, "alice", None)
                .await
                .unwrap();
            let (mut stream, mut server) = connection(true);
            request(&mut server, 3, b"").await;
            request(&mut server, 0, b"").await;
            authenticate(&mut stream, &config, "alice", None)
                .await
                .unwrap();
            assert_eq!(response(&mut server).await, b"sample\0");
        }
    });
}

#[test]
fn gss_sends_binary_tokens_and_waits_for_mutual_authentication() {
    run(async {
        let (mut stream, mut server) = connection(false);
        request(&mut server, 8, b"challenge\0").await;
        request(&mut server, 8, b"proof").await;
        request(&mut server, 0, b"").await;
        let mut round = 0;
        gss::exchange(&mut stream, move |challenge| {
            round += 1;
            let token = match (round, challenge) {
                (1, None) => Some(b"\0\xff".to_vec()),
                (2, Some(b"challenge\0")) => Some(b"x\0y".to_vec()),
                (3, Some(b"proof")) => None,
                _ => panic!("unexpected GSSAPI step"),
            };
            Ok(gss::Step {
                token,
                complete: round == 3,
            })
        })
        .await
        .unwrap();
        authentication_ok(&mut stream).await.unwrap();
        assert_eq!(response(&mut server).await, b"\0\xff");
        assert_eq!(response(&mut server).await, b"x\0y");
        drop(stream);
        assert!(server.read_u8().await.is_err());
    });
}

#[test]
fn gss_rejects_premature_success() {
    run(async {
        let (mut stream, mut server) = connection(false);
        request(&mut server, 0, b"").await;
        let result = gss::exchange(&mut stream, |_| {
            Ok(gss::Step {
                token: Some(b"first".to_vec()),
                complete: false,
            })
        })
        .await;
        assert!(result.is_err());
    });
}
