# Review: `stellar-experimental/one-way-channel`

**Verdict:** reuse the `channel` contract unmodified, pinned to a reviewed commit. Do not use its factory. Write one small contract of our own for fees, session records, and deployment.

This is an internal review, not a professional audit. It does not satisfy the Mainnet audit gate in [ADR 0003](../adr/0003-compute-session-escrow.md).

| Item | Value |
| :--- | :--- |
| Repository | <https://github.com/stellar-experimental/one-way-channel> |
| Commit | `25dea1b303495a7a4184af7605bbb7671ff08da6` (2026-07-30) |
| License | Apache-2.0. Reuse and forks are allowed; keep the license and mark modified files |
| SDK | `soroban-sdk` 25.3.0 in its lockfile, the same version as this workspace |
| Upstream status | Its README states that the contracts have not been audited |

## What was checked

- Manual review of all contract source in `channel` and `channel-factory`.
- Upstream tests: 26 of 26 passed for `channel` and 2 of 2 for `channel-factory`.
- Six additional tests written for this review. All confirmed the behavior described below.

Not checked: dependency advisories (`cargo-audit` was not installed), real signatures on Testnet, resource costs, or fuzzing.

## What is sound

- Vouchers bind the domain, network, channel address, and cumulative amount, so they cannot be replayed elsewhere.
- Only the difference above the amount already withdrawn is paid.
- State is written before the token transfer.
- A failed refund to the renter does not block payment to the provider.
- Each session is a separate contract, so a freeze or accounting error is limited to one session.
- There is no admin and no upgrade path in `channel`.

## Findings

Severity is relative to our compute use case.

| # | Severity | Finding | Response |
| :--- | :--- | :--- | :--- |
| 1 | High | No getter shows that a close has started. An already refundable channel returns the same values as a fresh one. A renter could start closing first, collect compute, and then refund everything | The agent reads the close state from ledger storage before starting and before each interval. Propose a getter upstream |
| 2 | Medium | A voucher above the channel balance pays nothing, not even the covered part | Reject any voucher above the balance off-chain. Upstream [PR 24](https://github.com/stellar-experimental/one-way-channel/pull/24) proposes partial payment |
| 3 | Medium | The factory admin can replace the channel WASM for future channels | Do not use the factory. Our contract pins the WASM hash with no setter |
| 4 | Medium | The refund waiting period is not validated. Zero gives the provider no protection | Our contract always sets the approved value |
| 5 | Low | No call extends storage TTL | Extend it from our contract. PR 24 also proposes this |
| 6 | Low | A provider cannot close without a signed voucher, so it cannot decline a session alone | The renter signs a voucher for zero when opening |
| 7 | Low | `top_up` emits no channel event | Read the balance or token events. PR 24 proposes an event |
| 8 | Info | There is no expiry. Only the renter can start a refund | Accepted in ADR 0003, Amendment 1 |

## Can it be used without a fork?

Yes. A throwaway prototype set a contract as the channel recipient and used the unmodified `channel` code:

- A relayer submitted claims with no authorization entries of its own.
- Closing without the provider's authorization failed.
- With a 50 USDC deposit and 12 USDC used, the provider received 10.80, the treasury 1.20, and the renter 38.00. No balance remained in either contract.

The prototype is not production code and is not included in this repository.

## Upstream plan

| Change | Status |
| :--- | :--- |
| Add a `close_effective_at_ledger` getter (finding 1) | Patch prepared locally, 27 of 27 channel tests pass. Not submitted |
| TTL, partial payment, and deposit event (findings 2, 5, 7) | Already proposed by another contributor in PR 24. Review and support it instead of duplicating it |
| Formal verification rules | Draft [PR 25](https://github.com/stellar-experimental/one-way-channel/pull/25). Its description says no rule covers the signature check |

A long-lived fork is needed only if we must change `channel` and upstream does not accept the change.
