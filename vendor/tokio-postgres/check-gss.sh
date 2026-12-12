#!/usr/bin/env bash
# Exercise the pgterm binary against an isolated MIT KDC and PostgreSQL 16.
set -euo pipefail
cd "$(dirname "$0")/../.."
if [[ "$(uname -s)" == Darwin ]]; then
    # Select MIT for the test to avoid macOS Keychain and its system ticket cache.
    export LIBGSSAPI_PREFIX="${LIBGSSAPI_PREFIX:-$(brew --prefix krb5)}"
    export PATH="$LIBGSSAPI_PREFIX/bin:$LIBGSSAPI_PREFIX/sbin:$PATH"
fi
for cmd in kdb5_util kadmin.local krb5kdc kinit docker openssl; do
    command -v "$cmd" >/dev/null || { echo "missing $cmd" >&2; exit 1; }
done
LIBGSSAPI_IMPL=mit cargo build --offline --locked --bin pgterm

umask 077
work="$(mktemp -d "${TMPDIR:-/tmp}/pgcli-krb.XXXXXXXX")"
container=""
kdc=""
cleanup() {
    if [[ -n "$kdc" ]]; then
        kill "$kdc" 2>/dev/null || true
        wait "$kdc" 2>/dev/null || true
    fi
    if [[ -n "$container" ]]; then docker stop "$container" >/dev/null || true; fi
    rm -rf -- "$work"
}
trap cleanup EXIT
trap 'echo "GSSAPI integration failed on line $LINENO" >&2' ERR
export KRB5_CONFIG="$work/krb5.conf" KRB5_KDC_PROFILE="$work/kdc.conf"
export KRB5CCNAME="FILE:$work/client.ccache" KRB5_KTNAME="FILE:$work/server.keytab"
export KRB5_CLIENT_KTNAME="FILE:$work/client.keytab" KRB5RCACHEDIR="$work"
unset KRB5_TRACE KRB5RCACHENAME
port=$((20000 + RANDOM))
cat >"$KRB5_CONFIG" <<EOF
[libdefaults]
 default_realm = PGCLI.TEST
 dns_lookup_realm = false
 dns_lookup_kdc = false
 dns_canonicalize_hostname = false
 rdns = false
 udp_preference_limit = 1
[realms]
 PGCLI.TEST = {
  kdc = 127.0.0.1:$port
 }
EOF
cat >"$KRB5_KDC_PROFILE" <<EOF
[kdcdefaults]
 kdc_listen = ""
 kdc_tcp_listen = 127.0.0.1:$port
[realms]
 PGCLI.TEST = {
  database_name = $work/principal
  key_stash_file = $work/stash
  acl_file = $work/acl
 }
[logging]
 kdc = FILE:$work/kdc.log
EOF
kdb5_util create -s -P "$(openssl rand -hex 24)" >/dev/null
kadmin.local -q "addprinc -randkey alice" >/dev/null
kadmin.local -q "addprinc -randkey testpg/db.pgcli.test" >/dev/null
kadmin.local -q "ktadd -k $work/client.keytab alice" >/dev/null
kadmin.local -q "ktadd -k $work/server.keytab testpg/db.pgcli.test" >/dev/null
krb5kdc -n -P "$work/kdc.pid" &
kdc=$!
for attempt in {1..50}; do
    kill -0 "$kdc"
    if kinit -k -t "$work/client.keytab" alice 2>/dev/null; then break; fi
    sleep 0.1
done
kinit -k -t "$work/client.keytab" alice

container="$(docker run --rm --detach --publish 127.0.0.1::5432 --tmpfs /var/lib/postgresql/data:rw \
    --env POSTGRES_PASSWORD="$(openssl rand -hex 24)" --env POSTGRES_USER=alice --env POSTGRES_DB=postgres \
    --volume "$work/server.keytab:/test/service.keytab:ro" \
    --entrypoint /bin/sh postgres:16-alpine -ec '
        cp /test/service.keytab /tmp/service.keytab
        chmod 600 /tmp/service.keytab
        chown postgres:postgres /tmp/service.keytab
        printf "%s\n" "local all all trust" "host all alice all gss include_realm=0 krb_realm=PGCLI.TEST" >/tmp/gss_hba.conf
        exec docker-entrypoint.sh postgres -c hba_file=/tmp/gss_hba.conf -c krb_server_keyfile=/tmp/service.keytab')"
dbport="$(docker port "$container" 5432/tcp | cut -d: -f2)"
for attempt in {1..60}; do
    if docker exec "$container" pg_isready -h 127.0.0.1 -U alice -d postgres >/dev/null 2>&1; then break; fi
    sleep 0.2
done
printf '%s\n' '[main]' 'use_local_timezone = False' >"$work/pgclirc"
query() {
    env -i PATH="$PATH" HOME="$work" PGCLIRC="$work/pgclirc" KRB5_CONFIG="$KRB5_CONFIG" KRB5CCNAME="$KRB5CCNAME" \
        KRB5_CLIENT_KTNAME="FILE:$work/unused" PGREQUIREAUTH="$1" PGKRBSRVNAME="$2" \
        PGHOST=db.pgcli.test PGHOSTADDR=127.0.0.1 PGUSER=alice PGDATABASE=postgres PGPORT="$dbport" PGSSLMODE=disable \
        "${CARGO_TARGET_DIR:-target}/debug/pgterm" -w -t -c \
        "SELECT principal FROM pg_stat_gssapi WHERE pid=pg_backend_pid() AND gss_authenticated"
}
principal="$(query gss testpg)"
if [[ "$principal" != "alice@PGCLI.TEST" ]]; then
    printf "unexpected GSSAPI principal %q\n" "$principal" >&2
    exit 1
fi
if query '!gss' testpg >"$work/blocked" 2>&1 || query gss invalid_service >"$work/invalid" 2>&1; then
    echo "unexpected authentication success" >&2
    exit 1
fi
grep -q 'require_auth' "$work/blocked"
grep -q 'GSSAPI authentication failed' "$work/invalid"
echo "PostgreSQL GSSAPI login, require_auth and service selection passed"
