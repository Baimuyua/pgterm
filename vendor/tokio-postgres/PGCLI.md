# pgcli protocol metadata

This is the source from the published tokio-postgres 0.7.19 crate. The upstream MIT and Apache licenses are included. pgcli carries a local feature that exposes the original PostgreSQL command tag, column type OID and ReadyForQuery status to its output formatter and prompt. See `src/simple_query.rs` and `src/lib.rs`. The app opts into the feature through its Cargo manifest.
