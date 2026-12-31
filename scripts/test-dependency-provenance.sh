#!/usr/bin/env bash
# Negative and positive tests for scripts/verify-dependency-provenance.py
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
VERIFIER=(python3 "$ROOT/scripts/verify-dependency-provenance.py" --root "$ROOT")
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT

pass() { echo "  ✅ $*"; }
fail() { echo "  ❌ $*" >&2; exit 1; }

expect_pass() {
  local label="$1"
  shift
  if "$@" >/dev/null; then
    pass "$label"
  else
    fail "$label — expected pass"
  fi
}

expect_fail() {
  local label="$1"
  shift
  if "$@" >/dev/null 2>&1; then
    fail "$label — expected failure"
  fi
  pass "$label"
}

echo "=== Provenance verifier tests ==="

expect_pass "approved graph passes" "${VERIFIER[@]}"

# Unapproved Git URL in the lockfile
bad_url="$TMP/Cargo.lock.url"
sed 's#https://github.com/OpenZeppelin/stellar-contracts#https://github.com/evil/stellar-contracts#g' \
  "$ROOT/Cargo.lock" > "$bad_url"
expect_fail "unapproved Git URL fails" \
  "${VERIFIER[@]}" --lockfile "$bad_url"

# Unapproved package (rename one lockfile git package)
bad_pkg="$TMP/Cargo.lock.pkg"
python3 - "$ROOT/Cargo.lock" "$bad_pkg" <<'PY'
from pathlib import Path
import sys
src, dst = Path(sys.argv[1]), Path(sys.argv[2])
text = src.read_text().replace('name = "stellar-access"', 'name = "stellar-access-evil"', 1)
dst.write_text(text)
PY
expect_fail "unapproved Git package fails" \
  "${VERIFIER[@]}" --lockfile "$bad_pkg"

# Unapproved resolved commit
bad_rev="$TMP/Cargo.lock.rev"
sed 's/3f81125bed3114cc93f5fca6d13240082050269a/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa/g' \
  "$ROOT/Cargo.lock" > "$bad_rev"
expect_fail "unapproved resolved commit fails" \
  "${VERIFIER[@]}" --lockfile "$bad_rev"

# Allowlist tag drift vs a lockfile that still encodes a tag query
bad_tag_allowlist="$TMP/allowlist.tag.json"
python3 - "$ROOT/docs/security/dependency-allowlist.json" "$bad_tag_allowlist" <<'PY'
import json, sys
from pathlib import Path
data = json.loads(Path(sys.argv[1]).read_text())
data["git"][0]["tag"] = "v0.0.0-unapproved"
Path(sys.argv[2]).write_text(json.dumps(data))
PY
tagged_lock="$TMP/Cargo.lock.tag"
sed 's/?rev=3f81125bed3114cc93f5fca6d13240082050269a/?tag=v0.7.1/g' \
  "$ROOT/Cargo.lock" > "$tagged_lock"
expect_fail "unapproved tag fails" \
  "${VERIFIER[@]}" --allowlist "$bad_tag_allowlist" --lockfile "$tagged_lock"

# Expired advisory exception
expired="$TMP/exceptions.expired.json"
cat > "$expired" <<'EOF'
{
  "schema_version": 1,
  "exceptions": [
    {
      "id": "RUSTSEC-2000-0000",
      "rationale": "test",
      "owner": "ci",
      "review_date": "2020-01-01",
      "expires": "2020-01-02"
    }
  ]
}
EOF
expired_audit="$TMP/audit.toml"
cat > "$expired_audit" <<'EOF'
[advisories]
ignore = ["RUSTSEC-2000-0000"]
EOF
expect_fail "expired advisory exception fails" \
  "${VERIFIER[@]}" --exceptions "$expired" --audit-toml "$expired_audit"

echo "  ✅ All provenance verifier tests passed"
