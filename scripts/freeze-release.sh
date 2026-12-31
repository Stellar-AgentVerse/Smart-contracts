#!/usr/bin/env bash
# =============================================================================
# Record a Mainnet release-candidate freeze: commit, toolchain, lockfile hash,
# and local WASM hashes. This is the unsigned artifact template required by
# docs/security/MAINNET_RELEASE_CHECKLIST.md §2. Signing the note is a
# maintainer action — this script does not claim a signature.
# =============================================================================
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

OUT_DIR="${FREEZE_OUT_DIR:-./deploy-artifacts}"
TARGET="wasm32v1-none"
RELEASE_DIR="target/${TARGET}/release"
TIMESTAMP="$(date -u +%Y-%m-%dT%H:%M:%SZ)"

log_section() { echo ""; echo "=== $1 ==="; }
log_info()    { echo "  ℹ️  $*"; }
log_ok()      { echo "  ✅ $*"; }
fail()        { echo "  ❌ $*" >&2; exit 1; }

sha256_file() {
  local file="$1"
  if command -v sha256sum >/dev/null 2>&1; then
    sha256sum "$file" | awk '{print $1}'
  elif command -v shasum >/dev/null 2>&1; then
    shasum -a 256 "$file" | awk '{print $1}'
  else
    fail "No SHA-256 tool found."
  fi
}

command -v cargo >/dev/null 2>&1 || fail "Missing cargo"
command -v git >/dev/null 2>&1 || fail "Missing git"
[[ -f Cargo.lock ]] || fail "Cargo.lock missing"

COMMIT="$(git rev-parse HEAD)"
if [[ -n "$(git status --porcelain)" ]]; then
  fail "Working tree is dirty. Freeze only from a clean commit."
fi

log_section "Release freeze"
log_info "Commit: ${COMMIT}"

RUSTC_VERSION="$(rustc --version)"
CARGO_VERSION="$(cargo --version)"
STELLAR_VERSION="$(stellar --version 2>/dev/null | head -n 1 || echo "stellar CLI not installed")"
LOCK_HASH="$(sha256_file Cargo.lock)"
HOST="$(rustc -vV | awk -F': ' '/^host:/{print $2}')"

log_info "rustc: ${RUSTC_VERSION}"
log_info "cargo: ${CARGO_VERSION}"
log_info "host: ${HOST}"
log_info "stellar: ${STELLAR_VERSION}"
log_info "Cargo.lock SHA-256: ${LOCK_HASH}"

log_section "Build release WASM"
SOROBAN_SDK_BUILD_SYSTEM_SUPPORTS_SPEC_SHAKING_V2=1 \
  cargo build --target "${TARGET}" --release
[[ -f "${RELEASE_DIR}/my_token.wasm" ]] || fail "my_token.wasm missing"
[[ -f "${RELEASE_DIR}/prompt_marketplace.wasm" ]] || fail "prompt_marketplace.wasm missing"

TOKEN_HASH="$(sha256_file "${RELEASE_DIR}/my_token.wasm")"
MKT_HASH="$(sha256_file "${RELEASE_DIR}/prompt_marketplace.wasm")"
log_ok "MyToken WASM SHA-256: ${TOKEN_HASH}"
log_ok "PromptMarketplace WASM SHA-256: ${MKT_HASH}"

mkdir -p "$OUT_DIR"
REPORT="${OUT_DIR}/release-freeze-${TIMESTAMP//:/-}.json"
python3 - "$REPORT" <<PY
import json, sys
path = sys.argv[1]
json.dump({
  "timestamp": "${TIMESTAMP}",
  "commit": "${COMMIT}",
  "rustc": "${RUSTC_VERSION}",
  "cargo": "${CARGO_VERSION}",
  "host": "${HOST}",
  "stellar_cli": "${STELLAR_VERSION}",
  "cargo_lock_sha256": "${LOCK_HASH}",
  "wasm": {
    "my_token": "${TOKEN_HASH}",
    "prompt_marketplace": "${MKT_HASH}"
  },
  "signed": False,
  "note": "Unsigned freeze artifact. Attach signatures in docs/security/AUDIT_PROCESS.md before Mainnet deploy."
}, open(path, "w"), indent=2)
print()
PY

log_ok "Wrote ${REPORT}"
log_info "This file is not a signed release note until a maintainer signs it."
