#!/usr/bin/env bash
# Create a local, disposable PostgreSQL cluster with a random password and port.
set -euo pipefail
cd "$(dirname "$0")/.."
if [[ "${1:-}" == "--compare-pgcli" ]]; then
  export PGCLI_BENCH_BIN
  PGCLI_BENCH_BIN="$(command -v "${PGCLI_BIN:-pgcli}")" || {
    echo 'Set PGCLI_BIN to the original Python pgcli executable.' >&2
    exit 1
  }
fi
export PGCLI_TEST_PASSWORD
PGCLI_TEST_PASSWORD="$(openssl rand -hex 24)"
container="$(POSTGRES_PASSWORD="$PGCLI_TEST_PASSWORD" docker run --rm -d --tmpfs /var/lib/postgresql/data -e POSTGRES_PASSWORD -p 127.0.0.1::5432 postgres:16-alpine)"
trap 'docker stop "$container" >/dev/null' EXIT
export PGCLI_TEST_PORT
PGCLI_TEST_PORT="$(docker port "$container" 5432/tcp | awk -F: '{print $NF}')"
for _ in {1..60}; do
  if docker exec "$container" pg_isready -h 127.0.0.1 -U postgres >/dev/null 2>&1; then break; fi
  sleep 1
done
docker exec "$container" pg_isready -h 127.0.0.1 -U postgres >&2
if [[ "${1:-}" == "--compare-pgcli" ]]; then
  docker exec "$container" postgres --version >&2
  cargo bench --locked -p pgterm --bench compare_pgcli
  exit
fi
cargo test --locked -p pgterm-completion --test postgres -- --ignored
cargo test --locked -p pgterm --test cli -- --ignored
if [[ -n "${PGCLI_TEST_IPYTHON:-}" ]]; then
  ./extensions/ipython/build.sh
  export PGCLI_TEST_PYTHONPATH="${CARGO_TARGET_DIR:-$PWD/target}/ipython"
  cargo test --locked -p pgterm --test ipython -- --ignored
fi
