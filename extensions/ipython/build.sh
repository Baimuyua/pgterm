#!/usr/bin/env bash
# Keep the Python host's import path separate from the standalone executable.
set -euo pipefail
cd "$(dirname "$0")/../.."
target="${CARGO_TARGET_DIR:-$PWD/target}"
cargo build --locked -p pgterm-ipython --features extension-module "$@"
profile=debug
for opt in "$@"; do
  if [[ "$opt" == "--release" ]]; then profile=release; fi
done
case "$(uname -s)" in
  Darwin) suffix=dylib ;;
  Linux) suffix=so ;;
  *) echo "Unsupported host" >&2; exit 1 ;;
esac
# Keep %load_ext pgcli.magic available to existing IPython profiles.
for module in pgterm pgcli; do
  mkdir -p "$target/ipython/$module"
  cp "$target/$profile/libmagic.$suffix" "$target/ipython/$module/magic.so"
  touch "$target/ipython/$module/__init__.py"
done
printf 'PYTHONPATH=%q ipython\n' "$target/ipython"
