# pgcli protocol metadata

This is the source from the published tokio-postgres 0.7.19 crate. The upstream MIT and Apache licenses are included. pgcli carries a local feature that exposes the original PostgreSQL command tag, column type OID and ReadyForQuery status to its output formatter and prompt. See `src/simple_query.rs` and `src/lib.rs`. The app opts into the feature through its Cargo manifest.

With the metadata feature, `with_simple_query_rows` sets a scoped decoder and optional retention limit for synchronous reads. The collector in `src/row_limit.rs` groups decoded cells by statement before releasing each wire buffer. The stream consumes discarded DataRow frames without allocating rows. It forwards the original command tag and all errors and restores the previous setting on return or unwind.

## Authentication

The pgcli fork also extends startup authentication. Both the connection string parser and the corresponding `tokio_postgres::Config` setters accept the following options.

| Option | Effect |
| --- | --- |
| `krbsrvname` | Uses the selected database hostname and this Kerberos service name, defaulting to `postgres`. The [GSSAPI exchange](https://www.postgresql.org/docs/current/gssapi-auth.html) uses the system credential cache, requests mutual authentication and never delegates credentials. Use TLS for transport encryption. |
| `oauth_token` | Accepts an [OAuth access token](https://www.postgresql.org/docs/18/sasl-authentication.html) over TLS. The token is separate from the password and pins the login to OAUTHBEARER. The caller supplies a TLS connector that verifies the server identity. pgcli requires `sslmode=verify-full`. |
| `oauth_discovery` | Setting this to `1` requests OAuth metadata over TLS. The driver sends an empty `auth` field and completes the failed SASL exchange. The application's OAuth client can downcast the returned error's source to `tokio_postgres::OAuthChallenge`, validate its `discovery` URI against the configured issuer, and use the optional `scope`. Reconnect with `oauth_token` after acquiring the token. These options are mutually exclusive. |
| `require_auth` | Accepts a comma-separated list of permitted methods or a list of methods each prefixed with `!` to deny them. See [PostgreSQL connection parameters](https://www.postgresql.org/docs/current/libpq-connect.html#LIBPQ-CONNECT-REQUIRE-AUTH). An unsupported method such as SSPI still fails. |

Linux builds need libclang, pkg-config and Kerberos development headers. macOS builds can use the system GSS framework. The [libgssapi](https://docs.rs/libgssapi/latest/libgssapi/) bindings run blocking Kerberos operations on Tokio's blocking pool.

From the repository root, run `cargo test --locked -p tokio-postgres --lib` for the startup protocol and configuration tests. The vendored crate omits the upstream integration suite and benchmarks, so their targets and development dependencies have been removed.

For a real Kerberos login, run `./vendor/tokio-postgres/check-gss.sh` after caching the Cargo dependencies. This requires Docker, OpenSSL and MIT Kerberos client and KDC utilities. On macOS the script selects Homebrew's MIT Kerberos for the test. It creates an isolated realm and a PostgreSQL 16 container listening on loopback, checks the authenticated principal via `pg_stat_gssapi`, verifies both policy and service-name failures, and cleans up the test credentials.
