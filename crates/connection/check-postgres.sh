#!/usr/bin/env bash
# Builds locally. Generates only ephemeral test credentials and a test CA.
set -euo pipefail
cd "$(dirname "$0")"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/../../target}"
export CARGO_HOME="${CARGO_HOME:-$HOME/.cargo}"
export RUSTUP_HOME="${RUSTUP_HOME:-$HOME/.rustup}"
home="$(mktemp -d "${TMPDIR:-/tmp}/pgcli-transport.XXXXXXXX")"
container=""
agent_pid=""
cleanup() {
    if [ -n "$agent_pid" ]; then
        kill "$agent_pid" 2>/dev/null || true
        wait "$agent_pid" 2>/dev/null || true
    fi
    if [ -n "$container" ]; then docker stop "$container" >/dev/null; fi
    rm -rf -- "$home"
}
trap cleanup EXIT
umask 077
# Use an isolated, newly generated identity. Never access the user's agent.
socket="$home/agent"
env -i PATH="$PATH" HOME="$home" ssh-agent -D -a "$socket" >/dev/null &
agent_pid=$!
for attempt in {1..100}; do
    if [ -S "$socket" ]; then break; fi
    sleep 0.05
done
test -S "$socket"
env -i PATH="$PATH" HOME="$home" ssh-keygen -q -t ed25519 -f "$home/agent_key" -N "" -C pgcli-test
env -i PATH="$PATH" HOME="$home" SSH_AUTH_SOCK="$socket" ssh-add -q "$home/agent_key"
openssl req -x509 -newkey rsa:2048 -nodes -days 1 -subj /CN=pgcli-test-root -keyout "$home/root.key" -out "$home/root.crt" 2>/dev/null
openssl req -newkey rsa:2048 -nodes -subj /CN=pgcli.test -keyout "$home/server.key" -out "$home/server.csr" 2>/dev/null
printf 'subjectAltName=DNS:pgcli.test\n' > "$home/server.ext"
openssl x509 -req -in "$home/server.csr" -CA "$home/root.crt" -CAkey "$home/root.key" -CAcreateserial -days 1 -extfile "$home/server.ext" -out "$home/server.crt" 2>/dev/null
openssl x509 -req -in "$home/server.csr" -signkey "$home/server.key" -days 1 -extfile "$home/server.ext" -out "$home/self.crt" 2>/dev/null
container="$(docker run --rm --detach --publish 127.0.0.1::5432 --tmpfs /var/lib/postgresql/data:rw \
    --env POSTGRES_PASSWORD=test:only --env POSTGRES_HOST_AUTH_METHOD=scram-sha-256 \
    --volume "$home/server.crt:/cert/server.crt:ro" --volume "$home/server.key:/cert/server.key:ro" --volume "$home/self.crt:/cert/self.crt:ro" \
    --entrypoint /bin/sh postgres:16-alpine -ec '
        cp /cert/server.* /tmp/
        chmod 600 /tmp/server.key
        chown postgres:postgres /tmp/server.*
        printf "%s\n" "local all all trust" "hostnossl all sslonly all reject" "hostssl all clearonly all reject" "host all all all scram-sha-256" >/tmp/pgcli_hba.conf
        exec docker-entrypoint.sh postgres -c hba_file=/tmp/pgcli_hba.conf -c ssl=on -c ssl_cert_file=/tmp/server.crt -c ssl_key_file=/tmp/server.key')"
port="$(docker port "$container" 5432/tcp | head -1 | cut -d: -f2)"
for attempt in {1..100}; do
    if docker logs "$container" 2>&1 | grep -q "listening on IPv4 address"; then break; fi
    sleep 0.2
done
cat > "$home/.pg_service.conf" <<EOF
[testing]
host=pgcli.test
hostaddr=127.0.0.1
port=$port
user=postgres
dbname=postgres
application_name=pgcli test
sslmode=verify-full
sslrootcert=$home/root.crt
EOF
printf 'pgcli.test:%s:postgres:postgres:test\\:only\n' "$port" > "$home/.pgpass"
check_session() {
    env -i PATH="$PATH" HOME="$home" CARGO_HOME="$CARGO_HOME" RUSTUP_HOME="$RUSTUP_HOME" \
        PGCLI_TEST_HOME="$home" PGCLI_TEST_PORT="$port" CARGO_TARGET_DIR="$CARGO_TARGET_DIR" SSH_AUTH_SOCK="$socket" \
        cargo test --locked --offline --test postgres -- --ignored --exact "$1"
}
check_session authenticated_pg_session
docker exec "$container" /bin/sh -ec 'cp /cert/self.crt /tmp/server.crt; chown postgres:postgres /tmp/server.crt; kill -HUP 1'
# Do not run the negative trust tests against a still-cached CA-signed cert.
for attempt in {1..30}; do
    openssl s_client -starttls postgres -connect "127.0.0.1:$port" </dev/null 2>/dev/null |
        openssl x509 -out "$home/actual.crt" 2>/dev/null || true
    if cmp -s "$home/self.crt" "$home/actual.crt"; then break; fi
    sleep 0.1
done
if ! cmp -s "$home/self.crt" "$home/actual.crt"; then
    docker logs "$container" 2>&1 | tail -10 >&2
    exit 1
fi
check_session self_signed_pg_session
