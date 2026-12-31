# Vendored channel WASM

Unmodified build of the `channel` contract used by `ComputeRouter` as the vault for each session.

| Item | Value |
| :--- | :--- |
| Source | <https://github.com/stellar-experimental/one-way-channel> |
| Commit | `25dea1b303495a7a4184af7605bbb7671ff08da6` |
| License | Apache-2.0, see [LICENSE](./LICENSE) |
| SHA-256 | See [channel.wasm.sha256](./channel.wasm.sha256) |
| Rust | 1.96.0 |
| Stellar CLI | 30.0.1 |
| SDK | `soroban-sdk` 25.3.0, from the upstream lockfile |

The SHA-256 is also the on-chain WASM hash, which is compiled into the router.

`make channel-verify` checks the committed file against its hash. `make channel-rebuild` clones the pinned commit, builds it, and compares the result. The rebuild needs the exact tool versions above, because the WASM records them.

Do not edit or replace this file without updating the review in `docs/security/ONE_WAY_CHANNEL_REVIEW.md`.
