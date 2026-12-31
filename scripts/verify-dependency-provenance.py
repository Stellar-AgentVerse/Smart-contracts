#!/usr/bin/env python3
"""Verify Cargo.toml / Cargo.lock against the dependency allowlist and advisory exceptions.

Fails when a Git dependency is added, removed, retargeted, or resolved to an
unapproved commit, or when an advisory exception is missing required fields
or past its expiry. See docs/security/DEPENDENCY_PROVENANCE.md.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import re
import subprocess
import sys
from datetime import date, datetime
from pathlib import Path


GIT_SOURCE_RE = re.compile(
    r'^source = "git\+(?P<url>[^"?]+)(?:\?(?P<qs>[^"#]*))?#(?P<rev>[0-9a-f]+)"$'
)
NAME_RE = re.compile(r'^name = "(?P<name>[^"]+)"$')
GIT_TOML_RE = re.compile(
    r'git\s*=\s*"(?P<url>[^"]+)"',
)
REV_TOML_RE = re.compile(r'rev\s*=\s*"(?P<rev>[^"]+)"')
TAG_TOML_RE = re.compile(r'tag\s*=\s*"(?P<tag>[^"]+)"')


def fail(message: str) -> None:
    print(f"  ❌ {message}", file=sys.stderr)
    raise SystemExit(1)


def ok(message: str) -> None:
    print(f"  ✅ {message}")


def info(message: str) -> None:
    print(f"  ℹ️  {message}")


def parse_lockfile_git_packages(lockfile: Path) -> list[dict[str, str]]:
    packages: list[dict[str, str]] = []
    current_name: str | None = None
    for raw in lockfile.read_text().splitlines():
        line = raw.strip()
        name_match = NAME_RE.match(line)
        if name_match:
            current_name = name_match.group("name")
            continue
        source_match = GIT_SOURCE_RE.match(line)
        if source_match and current_name:
            qs = source_match.group("qs") or ""
            params = dict(part.split("=", 1) for part in qs.split("&") if "=" in part)
            packages.append(
                {
                    "name": current_name,
                    "url": source_match.group("url"),
                    "rev": source_match.group("rev"),
                    "tag": params.get("tag", ""),
                    "rev_param": params.get("rev", ""),
                }
            )
    return packages


def parse_manifest_git_deps(manifest: Path) -> list[dict[str, str]]:
    text = manifest.read_text()
    deps: list[dict[str, str]] = []
    # Match `{ git = "...", rev = "...", tag = "..." }` tables in one line or across a few.
    for block in re.findall(r"\{[^{}]*git\s*=[^{}]*\}", text, flags=re.DOTALL):
        url_match = GIT_TOML_RE.search(block)
        if not url_match:
            continue
        rev_match = REV_TOML_RE.search(block)
        tag_match = TAG_TOML_RE.search(block)
        deps.append(
            {
                "file": str(manifest),
                "url": url_match.group("url"),
                "rev": rev_match.group("rev") if rev_match else "",
                "tag": tag_match.group("tag") if tag_match else "",
            }
        )
    return deps


def sha256_file(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as handle:
        for chunk in iter(lambda: handle.read(65536), b""):
            digest.update(chunk)
    return digest.hexdigest()


def run_cmd(args: list[str], first_line: bool = True) -> str:
    try:
        result = subprocess.run(args, check=False, capture_output=True, text=True)
    except FileNotFoundError:
        return f"{args[0]} not found"
    output = (result.stdout or result.stderr).strip()
    if not output:
        return f"{args[0]} produced no output"
    return output.splitlines()[0] if first_line else output


def load_json(path: Path) -> dict:
    try:
        return json.loads(path.read_text())
    except json.JSONDecodeError as exc:
        fail(f"Invalid JSON in {path}: {exc}")
    return {}


def parse_iso_date(value: str, field: str, source: Path) -> date:
    try:
        return datetime.strptime(value, "%Y-%m-%d").date()
    except ValueError:
        fail(f"{source}: {field} must be YYYY-MM-DD, got {value!r}")
    return date.min


def verify_allowlist(
    allowlist: dict,
    lock_packages: list[dict[str, str]],
    manifest_deps: list[dict[str, str]],
) -> None:
    git_entries = allowlist.get("git") or []
    if not git_entries:
        fail("Allowlist git[] is empty but this workspace still uses Git dependencies.")

    allowed_by_url: dict[str, dict] = {}
    allowed_packages: dict[str, dict] = {}
    for entry in git_entries:
        for required in ("url", "owner", "rev", "packages"):
            if required not in entry:
                fail(f"Allowlist git entry missing {required}")
        if len(entry["rev"]) != 40 or any(c not in "0123456789abcdef" for c in entry["rev"]):
            fail(f"Allowlist rev is not a 40-char lowercase git SHA: {entry['rev']}")
        allowed_by_url[entry["url"]] = entry
        for package in entry["packages"]:
            allowed_packages[package] = entry

    lock_names = {pkg["name"] for pkg in lock_packages}
    for package_name, entry in allowed_packages.items():
        if package_name not in lock_names:
            fail(f"Allowlisted package {package_name} is missing from Cargo.lock")

    for pkg in lock_packages:
        entry = allowed_packages.get(pkg["name"])
        if entry is None:
            fail(
                f"Unapproved Git package in Cargo.lock: {pkg['name']} "
                f"from {pkg['url']}@{pkg['rev']}"
            )
        if pkg["url"] != entry["url"]:
            fail(
                f"{pkg['name']}: Git URL {pkg['url']} does not match allowlist {entry['url']}"
            )
        if pkg["rev"] != entry["rev"]:
            fail(
                f"{pkg['name']}: resolved commit {pkg['rev']} does not match "
                f"allowlist {entry['rev']}"
            )
        expected_rev_param = entry["rev"]
        if pkg["rev_param"] and pkg["rev_param"] != expected_rev_param:
            fail(
                f"{pkg['name']}: Cargo.lock rev query {pkg['rev_param']} "
                f"does not match allowlist {expected_rev_param}"
            )
        if pkg["tag"] and entry.get("tag") and pkg["tag"] != entry["tag"]:
            fail(
                f"{pkg['name']}: Cargo.lock tag {pkg['tag']} does not match "
                f"allowlist {entry['tag']}"
            )
        ok(f"{pkg['name']} → {pkg['url']}@{pkg['rev']}")

    for dep in manifest_deps:
        entry = allowed_by_url.get(dep["url"])
        if entry is None:
            fail(f"Unapproved Git URL in {dep['file']}: {dep['url']}")
        if not dep["rev"]:
            fail(
                f"{dep['file']}: Git dependency on {dep['url']} is not pinned with rev = "
                f"(tag-only pins are not an immutable trust boundary)"
            )
        if dep["rev"] != entry["rev"]:
            fail(
                f"{dep['file']}: rev {dep['rev']} does not match allowlist {entry['rev']}"
            )
        if dep["tag"] and entry.get("tag") and dep["tag"] != entry["tag"]:
            fail(
                f"{dep['file']}: tag {dep['tag']} does not match allowlist {entry['tag']}"
            )


def verify_exceptions(exceptions_path: Path, audit_toml: Path) -> None:
    payload = load_json(exceptions_path)
    exceptions = payload.get("exceptions") or []
    today = date.today()
    ids: list[str] = []
    for item in exceptions:
        for required in ("id", "rationale", "owner", "review_date", "expires"):
            if not item.get(required):
                fail(f"{exceptions_path}: exception missing {required}")
        parse_iso_date(item["review_date"], "review_date", exceptions_path)
        expires = parse_iso_date(item["expires"], "expires", exceptions_path)
        if expires <= today:
            fail(
                f"Advisory exception {item['id']} expired on {item['expires']}. "
                "Remove it or re-review and extend the expiry."
            )
        ids.append(item["id"])

    audit_text = audit_toml.read_text() if audit_toml.exists() else ""
    ignored = re.findall(r'"((?:RUSTSEC|CVE|GHSA|YANKED)[^"]*)"', audit_text)
    if sorted(ids) != sorted(ignored):
        fail(
            f"advisory-exceptions.json ids {ids} do not match .cargo/audit.toml ignore "
            f"list {ignored}"
        )
    if ids:
        ok(f"Advisory exceptions in sync ({len(ids)}), none expired")
    else:
        ok("No advisory exceptions; cargo audit must pass clean")


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--root",
        type=Path,
        default=Path(__file__).resolve().parent.parent,
        help="Workspace root",
    )
    parser.add_argument("--allowlist", type=Path, default=None)
    parser.add_argument("--lockfile", type=Path, default=None)
    parser.add_argument("--exceptions", type=Path, default=None)
    parser.add_argument("--audit-toml", type=Path, default=None)
    args = parser.parse_args()

    root: Path = args.root
    allowlist_path = args.allowlist or root / "docs/security/dependency-allowlist.json"
    lockfile = args.lockfile or root / "Cargo.lock"
    exceptions_path = args.exceptions or root / "docs/security/advisory-exceptions.json"
    audit_toml = args.audit_toml or root / ".cargo/audit.toml"

    print("=== Dependency provenance verification ===")
    for path in (allowlist_path, lockfile, exceptions_path, audit_toml):
        if not path.exists():
            fail(f"Missing required file: {path}")

    rustc = run_cmd(["rustc", "--version"])
    rustc_verbose = run_cmd(["rustc", "-vV"], first_line=False)
    host_line = next((line for line in rustc_verbose.splitlines() if line.startswith("host:")), "host: unknown")
    lock_hash = sha256_file(lockfile)
    allowlist = load_json(allowlist_path)
    approved_revs = ", ".join(sorted({entry["rev"] for entry in allowlist.get("git", [])}))

    info(f"rustc: {rustc}")
    info(f"{host_line}")
    info(f"Cargo.lock SHA-256: {lock_hash}")
    info(f"Approved git revision(s): {approved_revs}")
    info(f"Allowlist reviewed_at: {allowlist.get('reviewed_at', 'unknown')}")

    manifests = [root / "Cargo.toml", *sorted((root / "contracts").glob("*/Cargo.toml"))]
    manifest_deps: list[dict[str, str]] = []
    for manifest in manifests:
        if manifest.exists():
            manifest_deps.extend(parse_manifest_git_deps(manifest))

    lock_packages = parse_lockfile_git_packages(lockfile)
    if not lock_packages:
        fail("Cargo.lock contains no git dependencies; allowlist.git would be stale.")

    verify_allowlist(allowlist, lock_packages, manifest_deps)
    verify_exceptions(exceptions_path, audit_toml)
    ok("Provenance allowlist, manifests, lockfile, and advisory exceptions agree")


if __name__ == "__main__":
    try:
        main()
    except SystemExit:
        raise
    except Exception as exc:  # pragma: no cover - unexpected parser bugs
        fail(str(exc))
