#!/usr/bin/env bash
# Verify the vendored channel WASM. With --rebuild, also reproduce it from source.
set -euo pipefail

REPO_URL="https://github.com/stellar-experimental/one-way-channel"
REV="25dea1b303495a7a4184af7605bbb7671ff08da6"
VENDOR_DIR="$(cd "$(dirname "$0")/.." && pwd)/contracts/compute_router/vendor/one-way-channel"

sha256() {
  if command -v sha256sum >/dev/null 2>&1; then
    sha256sum "$1" | cut -d' ' -f1
  else
    shasum -a 256 "$1" | cut -d' ' -f1
  fi
}

expected="$(cut -d' ' -f1 "$VENDOR_DIR/channel.wasm.sha256")"
actual="$(sha256 "$VENDOR_DIR/channel.wasm")"
if [ "$actual" != "$expected" ]; then
  echo "FAIL: channel.wasm is $actual, expected $expected" >&2
  exit 1
fi
echo "OK: vendored channel.wasm matches $expected"

if [ "${1:-}" = "--rebuild" ]; then
  workdir="$(mktemp -d)"
  trap 'rm -rf "$workdir"' EXIT
  git clone --quiet "$REPO_URL" "$workdir/src"
  git -C "$workdir/src" checkout --quiet "$REV"
  (cd "$workdir/src" && stellar contract build --locked --package channel)
  rebuilt="$(sha256 "$workdir/src/target/wasm32v1-none/release/channel.wasm")"
  if [ "$rebuilt" != "$expected" ]; then
    echo "FAIL: rebuilt WASM is $rebuilt, expected $expected" >&2
    exit 1
  fi
  echo "OK: rebuilt WASM from $REV matches"
fi
