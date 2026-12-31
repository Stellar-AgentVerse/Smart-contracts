# Dependency provenance and reproducible audit policy

Trusted computing base for the Soroban workspace. Required by
[#9](https://github.com/Stellar-AgentVerse/Smart-contracts/issues/9).

A Git tag is **not** immutable provenance. The allowlist's `rev` field (full
commit SHA) and `Cargo.lock` are the trust boundary.

## Trusted sources

| Source | What is approved | Pin |
|---|---|---|
| crates.io (`registry+https://github.com/rust-lang/crates.io-index`) | Transitive crates resolved by Cargo | `Cargo.lock` checksums |
| `https://github.com/OpenZeppelin/stellar-contracts` | `stellar-access`, `stellar-contract-utils`, `stellar-governance`, `stellar-macros`, `stellar-tokens` | git `rev` `3f81125bed3114cc93f5fca6d13240082050269a` (tag `v0.7.1` is documentation only) |

crates.io also publishes those OpenZeppelin packages at `0.7.1` and `0.7.2`.
This workspace does **not** retarget to crates.io in this policy revision:
doing so would change `Cargo.lock` sources and must be its own reviewed
lockfile PR (upstream diff, compatibility, security impact, allowlist update).

Machine-readable allowlist:
[`docs/security/dependency-allowlist.json`](dependency-allowlist.json).

## Local commands

```bash
# Compare Cargo.toml, Cargo.lock, and the allowlist. Also checks advisory
# exception expiry against .cargo/audit.toml.
make provenance

# Negative tests: unapproved Git URL / package / tag / commit, expired exception.
make provenance-test

# cargo audit (same command CI runs)
make audit

# Record commit + toolchain + lockfile hash + WASM hashes (unsigned freeze).
make freeze-release
```

CI runs provenance, provenance-test, and audit as **distinct named steps**
before test/clippy/fmt output is treated as evidence.

## Updating a dependency

Dependency-update PRs must include:

1. The upstream release or commit diff being pulled.
2. Compatibility assessment against `MyToken` / `PromptMarketplace` public API.
3. Security impact (new advisories, yanked crates, git retarget).
4. An intentional `Cargo.lock` update **and** a matching allowlist edit
   (`rev`, `packages`, `reviewed_at`).
5. `make provenance` and `make provenance-test` passing.

A PR that only bumps `Cargo.lock` without the allowlist is rejected by
`make provenance`.

## Advisory exceptions

Every ignored/yanked advisory lives in
[`docs/security/advisory-exceptions.json`](advisory-exceptions.json) with
rationale, owner, review date, and **expiry**. `.cargo/audit.toml` `ignore`
must list the same ids. CI fails when an exception expires. There are
currently **no** exceptions — `cargo audit` must pass clean.

## Emergency rollback of a compromised revision

1. Pause Mainnet `MyToken` if contracts built from the bad revision are live
   (`docs/operations/MONITORING_AND_INCIDENT_RESPONSE.md`).
2. Revert `Cargo.toml` workspace git `rev`, `Cargo.lock`, and
   `docs/security/dependency-allowlist.json` to the last reviewed commit
   (typically `git revert` of the dependency-update PR).
3. Run `make provenance`, `make audit`, and `make test`.
4. Rebuild WASM, record a new freeze (`make freeze-release`), and repeat the
   release gate before any redeploy.

Do not `cargo update` on a compromised day and hope the lockfile is fine —
the allowlist is what CI trusts.
