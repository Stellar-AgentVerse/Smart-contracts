# ADR 0003: Compute Session Escrow

## Status

Approved, including Amendment 1

The maintainer approved the original decision and its three open values: a renter-run signing client, a 24-hour challenge window, and a pilot limit of 100 USDC with a 10% fee. [Amendment 1](#amendment-1-reuse-one-way-channel) changes how the contract is built and is also approved. This ADR contains no contract code.

**Relationship to ADR 0002:** [ADR 0002](./0002-market-v1-settlement-and-creator-payout.md) excludes on-chain escrow from prompt purchases. This ADR supersedes that exclusion for compute sessions only. Prompt purchases keep following ADR 0002 until that product is removed.

## Amendment 1: Reuse `one-way-channel`

**Status:** Approved. Where this amendment conflicts with the sections below, the amendment applies.

Instead of writing the escrow from scratch, use the upstream [`channel`](https://github.com/stellar-experimental/one-way-channel) contract **unmodified** as the vault for each session. Write only a small `ComputeRouter` contract around it. The [review](../security/ONE_WAY_CHANNEL_REVIEW.md) explains the evidence and findings.

```mermaid
flowchart LR
    R[Renter] -->|open| C[ComputeRouter]
    C -->|deploys pinned WASM| V[Channel: holds the deposit]
    R -->|top_up, close_start, refund| V
    X[Provider or relayer] -->|claim| C
    C -->|settle or close| V
    V -->|amount used| C
    C -->|net amount| P[Provider]
    C -->|accrued fee| T[Treasury]
    V -->|unused deposit| R
```

### Router interface

| Function | Authorization | Behavior |
| :--- | :--- | :--- |
| `open(renter, provider, signer, deposit, terms_hash, expected_fee_bps, salt)` | Renter | Deploys a channel with the router as recipient and records the session |
| `claim(channel, cumulative, signature)` | Valid voucher | Settles the channel, pays the provider, and accrues the fee |
| `close(channel, cumulative, signature)` | Provider | Same as `claim`, then closes the channel and refunds the renter |
| `withdraw_fees()` | None | Sends accrued fees to the pinned treasury |
| Pause, fee, and admin functions | As in the original design | Pause affects `open` only |

Rules:

- The channel WASM hash is compiled into the router. The USDC address, treasury, deposit limits, and waiting period are fixed at construction. None of them has a setter.
- `claim` and `close` accept only channels that this router deployed. Otherwise a fake channel could report false amounts.
- Fees use the channel's cumulative withdrawn amount before and after the call, with the rate recorded at opening.
- The router holds accrued fees only. Session deposits stay in their channels.
- The router extends the TTL of its session record and of the channel.

### What changes from the approved design

| Topic | Original | With this amendment |
| :--- | :--- | :--- |
| Fund isolation | One shared contract | **One contract per session** |
| Renter exit | Through our contract | **Directly on the channel, even if the router has a defect** |
| Automatic expiry | Anyone can refund after expiry | **No expiry.** The renter must call `close_start`, wait, and call `refund` |
| Challenge window | 24 hours in seconds | 17,280 ledgers, about 24 hours at 5 seconds per ledger |
| Maximum deposit | Enforced on every deposit | Enforced on `open` only. A renter can still top up the channel directly |
| Pause | Blocks `open` and `top_up` | Blocks `open` only |
| Provider declines | Closes without a voucher | Uses a zero-value voucher signed by the renter at opening |
| Voucher format | `avcompv1` with a session ID | Upstream `chancmmt` format. The channel address identifies the session |

The main cost is losing automatic expiry. Funds are not lost, but a renter that disappears leaves them in the channel until it returns.

### Additional provider checks

Before starting and before each interval, the provider's agent must confirm that:

1. The router deployed the channel, and the channel uses the expected settings.
2. No close has started. Upstream has no getter for this, so the agent reads the channel's ledger storage.
3. The voucher total does not exceed the amount deposited, including what was already withdrawn.

The agent must redeem as soon as it sees a close start.

### Updated implementation slices

| Slice | Scope |
| :--- | :--- |
| 1 | Vendor the pinned channel WASM with its license, source commit, and a reproducible hash check |
| 2 | Router constructor, `open`, session registry, and TTL |
| 3 | `claim`, `close`, fee accounting, and `withdraw_fees` |
| 4 | Pause, fee changes, and admin transfer |
| 5 | Property and adversarial tests across the router and the real channel WASM |
| 6 | Testnet end-to-end run with real signatures |

The Mainnet audit must cover both the router and the pinned channel.

## Decision

Renters pay providers for GPU time through a **metered escrow session**:

1. The renter deposits USDC into a new `ComputeEscrow` contract.
2. While the job runs, the renter's client signs off-chain vouchers for the **total** owed so far.
3. The latest voucher can be redeemed on-chain at any time. The provider receives that amount minus the platform fee.
4. The unused deposit returns to the renter when the session closes or times out.

| Choice | Decision |
| :--- | :--- |
| Settlement asset | Circle USDC through its Stellar Asset Contract (SAC), pinned at construction as in ADR 0002 §1 |
| Payment model | One-way channel with cumulative ed25519 vouchers |
| Contract layout | One contract holding many isolated session records |
| Dispute model | No arbitrator. Either party stops, and exposure is limited by metering |
| Timeout | Refund becomes available after a challenge window, without the provider's cooperation |
| Platform fee | Charged only on redeemed amounts, with the rate fixed when the session opens |
| Admin access to session funds | None |
| Upgrades | None. A new version is a new contract instance |

### Example

A renter deposits 50 USDC for a machine at 1.20 USDC per hour, metered every 5 minutes (0.10 USDC per interval). They stop after 10 hours.

| Recipient | Amount |
| :--- | ---: |
| Provider | 10.80 USDC |
| Platform fee (10%) | 1.20 USDC |
| Renter refund | 38.00 USDC |
| **Total** | **50.00 USDC** |

This takes one opening transaction and a few settlement transactions, not 120 payments.

## Context

Compute differs from a prompt purchase in three ways:

- **The final price is unknown at the start.** Jobs stop early, fail, or run long.
- **Delivery is continuous.** Neither side should have to trust the other for the whole job.
- **The contract cannot observe the work.** It cannot tell whether a GPU is real or a training step was useful.

The current contracts do not cover this. `PromptMarketplace` burns a custom token immediately and has no custody, refund, or timeout. Neither contract extends storage TTL.

## Alternatives considered

| Option | Benefit | Why not |
| :--- | :--- | :--- |
| Trustless Work | Existing escrow product with milestones and dispute roles | Its documentation describes fixed milestone amounts. It does not state support for metered settlement or automatic timeout refunds |
| Deploy the reference `one-way-channel` as is | Closest existing design, with one isolated contract per channel | Its README says it is unaudited. Its source has no platform fee and no TTL extension |
| On-chain payment every interval | No voucher protocol | Needs a transaction and a network fee for every interval |
| Full payment at the end | Simplest contract | The provider carries the risk of the entire job |
| Arbitrated escrow | A human can judge quality | Slow and subjective, and the arbitrator becomes a trusted party over funds |

The original decision did not adopt the reference channel's code. Amendment 1 revisits this after a license and code review.

### One contract or one contract per session

| Criterion | Shared contract (chosen) | Contract per session |
| :--- | :--- | :--- |
| Indexing | One event source | Every instance must be discovered |
| Opening cost | One storage entry | One contract instance |
| Pause and fee policy | Applied once | Coordinated through a factory |
| Accounting bug | **Can affect every session** | Limited to one session |
| USDC issuer freezes the contract | **Affects every session** | Limited to one session |

The shared contract is easier to operate but has a larger blast radius. The solvency invariant, the per-session deposit cap, and an external audit are therefore mandatory. If the audit finds that isolation is needed, the voucher format still works with one contract per session.

## Roles

| Role | Can | Cannot |
| :--- | :--- | :--- |
| Renter | Open, top up, start closing | Withdraw immediately without the provider's cooperation |
| Voucher signer | Authorize cumulative payment up to the deposit | Redirect funds to another address |
| Provider | Close cooperatively | Claim more than the highest signed voucher |
| Anyone | Submit a valid voucher, trigger an eligible refund, send accrued fees to the treasury | Choose the recipient or the amount |
| Admin | Pause new deposits, set the fee for future sessions, transfer admin in two steps | Move session funds, change an open session, block an exit |

## Session lifecycle

```mermaid
stateDiagram-v2
    [*] --> Open: open
    Open --> Open: top_up / claim
    Open --> Closing: start_close (renter)
    Closing --> Closing: claim
    Open --> Closed: close (provider)
    Closing --> Closed: close (provider)
    Open --> Refunded: refund after expiry + window
    Closing --> Refunded: refund after window
    Closed --> Refunded: refund immediately
    Refunded --> [*]
```

| State | Vouchers accepted | Refund available |
| :--- | :--- | :--- |
| `Open` | Yes | At `expires_at + challenge_window` |
| `Closing` | Yes | At `closing_at + challenge_window` |
| `Closed` | No | Immediately |
| `Refunded` | No | Already completed |

In `Open` and `Closing`, vouchers remain valid until a refund **executes**, not merely until it becomes available. Providers must still redeem before the deadline, because anyone may trigger the refund from that moment.

There is no provider `accept` step. A provider starts work only after confirming the session on-chain. If it declines, it calls `close` with no voucher and the renter is refunded without waiting.

## Contract interface

Names and types are indicative. Behavior is normative.

| Function | Authorization | Behavior |
| :--- | :--- | :--- |
| `open(renter, provider, signer, deposit, expires_at, terms_hash, expected_fee_bps, salt)` | Renter | Creates the session and transfers the deposit in |
| `top_up(id, amount, expires_at)` | Renter | Adds funds. Expiry may stay the same or move later. `Open` and unexpired only |
| `claim(id, cumulative, signature)` | Valid voucher | Pays the unpaid difference to the provider |
| `close(id, voucher?)` | Provider | Redeems an optional final voucher, then sets `Closed` |
| `start_close(id)` | Renter | Starts the challenge window. `Open` and unexpired only |
| `refund(id)` | None | Sends the unclaimed deposit to the renter when eligible |
| `withdraw_fees()` | None | Sends accrued fees to the pinned treasury |
| `pause()` / `unpause()` | Admin | Affects `open` and `top_up` only |
| `set_fee_bps(bps)` | Admin | Applies to future sessions only |
| `propose_admin(address)` / `accept_admin()` | Current admin / proposed admin | Two-step transfer |

Design points:

- **Session ID:** the contract computes `sha256(XDR(renter, salt))`. Another account cannot reserve a renter's ID, and retrying the same `open` cannot create a second deposit.
- **Permissionless claims:** a relayer can redeem for a provider that is offline. Funds still go only to the stored provider.
- **Separate refunds and fees:** a renter or treasury that cannot receive USDC must not prevent the provider from being paid.
- **Terms hash:** commits to the off-chain offer: image digest, GPU class, rate, and interval. The contract stores it but does not interpret it.
- **No repeated session IDs:** records are never deleted. A recreated ID would make old vouchers valid again.

## Voucher format

The signer signs the XDR encoding of a map with these fields:

| Field | Type | Prevents |
| :--- | :--- | :--- |
| `domain` | `Symbol`, fixed to `avcompv1` | Reuse in another protocol |
| `network` | `BytesN<32>` | Reuse between Testnet and Mainnet |
| `contract` | `Address` | Reuse in another contract instance |
| `session` | `BytesN<32>` | Reuse in another session |
| `cumulative` | `i128` | Double payment, because it is a total and not an increment |

Rules:

- `cumulative` must be greater than the amount already claimed and no greater than the deposit.
- The signer is an ed25519 key generated for one session. It is never the renter's wallet key.
- Vouchers cannot be revoked. A renter who wants to stop paying stops signing.
- `ed25519_verify` panics on an invalid signature, so clients see a failed invocation and not a typed contract error.
- The implementation must publish test vectors shared by the contract and every client.

### Where the signing key lives

**The key must never be present on the provider's machine, including inside the job container.** A provider that reads it can claim the entire deposit.

For the MVP, the key lives in a client run by the renter outside the provider's machine. If that client goes offline, payment stops and the provider may stop the job after its grace period. Long jobs therefore need an always-on client or vouchers signed ahead for a limited number of intervals. Signing ahead increases the renter's exposure by the same amount.

A platform-operated signer is deferred. It would be more convenient, but a compromised or colluding platform could release a full deposit to the provider.

## Metering protocol

This part is off-chain and is not enforced by the contract.

1. The provider confirms the session, deposit, expiry, terms hash, and fee on-chain.
2. The provider runs one interval.
3. The renter's client checks the heartbeat, the job's progress, and that any checkpoint due was uploaded to storage the provider does not control.
4. If the checks pass, the client signs the new total.
5. If no voucher arrives within the grace period, the provider checkpoints and stops.
6. The provider, or a relayer acting for it, redeems periodically and always before the refund deadline.

### What this does and does not guarantee

| Risk | Limit |
| :--- | :--- |
| Renter stops paying | Provider loses the unpaid interval plus the grace period |
| Provider disappears | Renter loses paid work since the last external checkpoint, plus the wait for a refund |
| Provider fakes or degrades the GPU | Renter loses what was signed **before detection**. This can exceed one interval |
| Renter falsely claims poor quality | Provider loses the unpaid interval plus the grace period |

Vouchers prove that the renter agreed to pay. They do **not** prove that useful compute was performed.

## Accounting

All amounts are `i128` in USDC base units (7 decimals). Arithmetic must be checked.

```text
fee_total(x)   = floor(x * session.fee_bps / 10_000)

gross_delta    = cumulative - claimed
fee_delta      = fee_total(cumulative) - fee_total(claimed)
provider_delta = gross_delta - fee_delta
refund         = deposit - claimed
```

The fee is calculated from cumulative totals so that splitting a payment across many claims cannot change the total fee. Zero-value transfers are skipped.

### Invariants

1. `0 <= claimed <= deposit` for every session.
2. `claimed` never decreases.
3. At the end of a session, `provider paid + fee + refund == deposit`.
4. Contract USDC balance `>= sum(deposit - claimed)` over all non-refunded sessions `+ accrued_fees`.
5. A session's fee rate, provider, renter, signer, and terms never change after opening.
6. No admin function can reduce a session's balance or prevent `claim`, `close`, `start_close`, or `refund`.
7. State is written before any token transfer. A failed transfer reverts the entire call.

Invariant 4 uses `>=` because anyone can send USDC directly to the contract. That surplus is not recoverable in this version.

## Proposed parameters

| Parameter | Value | Can it change? |
| :--- | :--- | :--- |
| Challenge window | 24 hours | Fixed per contract instance |
| Maximum time to expiry | 30 days, checked on `open` and `top_up` | Fixed per contract instance |
| Minimum deposit | 1 USDC | Fixed per contract instance |
| Maximum deposit per session, including top-ups | 100 USDC for the pilot | Fixed per contract instance |
| Initial fee | 1000 bps (10%), matching ADR 0002 | Admin, future sessions only |
| Maximum fee | 2000 bps (20%) | Constant |
| Metering interval | 5 minutes | Per offer, off-chain |
| Grace period | 1 interval | Per offer, off-chain |

A 24-hour window gives an offline provider time to recover, but it locks the renter's unused funds for up to 24 hours when the provider does not cooperate.

Deadlines use ledger timestamps in seconds, so they do not depend on the time between ledgers. Storage TTL is still measured in ledgers.

## Storage and TTL

| Key | Tier | TTL extension |
| :--- | :--- | :--- |
| Admin, pending admin, USDC SAC, treasury, limits, current fee, paused flag, accrued fees | Instance | Every state-changing call |
| `Session(id)` | Persistent | `open`, `top_up`, and every state change |

- Session TTL must cover the time left until expiry, the challenge window, and a safety margin, up to the network maximum.
- The conversion from seconds to ledgers uses a conservative named constant.
- Temporary storage is forbidden for sessions, because expired temporary entries are deleted permanently.
- An archived persistent entry can be restored, so archival may delay an exit but must not lose funds. Clients must simulate transactions so that restoration is included.
- `accrued_fees` is shared, so claims write to the same instance entry and cannot run in parallel. This is acceptable at pilot scale and must be measured before raising limits.

## Threat model

| Threat | Mitigation | Remaining risk |
| :--- | :--- | :--- |
| Voucher replay | Domain, network, contract, session, and cumulative total | None known if the encoding matches the test vectors |
| Renter closes with a voucher unredeemed | Challenge window and permissionless claims | Provider loses it if neither it nor a relayer acts in time |
| Provider closes with an old voucher | Only harms the provider | The provider gives up the difference |
| Provider refuses to close | `start_close` or expiry | Funds stay locked for the window |
| Voucher key stolen | Fresh key per session, deposit cap | Up to the full remaining deposit goes to the provider |
| Fee raised before the renter's transaction lands | `expected_fee_bps` must match | The transaction fails and must be retried |
| Malicious or compromised admin | Cannot touch sessions or block exits | Can stop new deposits and set a future fee up to the cap |
| Renter cannot receive USDC | Refund is separate from claims | Refund waits until the renter's account can receive it |
| Provider cannot receive USDC | Provider checks its trustline before starting | Claims fail. If this is not fixed before the refund, the provider loses the payment |
| USDC issuer freezes the contract | Deposit cap | All exits stop until the issuer reverses it |
| Contract defect | Tests, audit, pause on deposits, low limits | No upgrade path. Existing sessions must exit under the deployed code |
| Fake providers and self-dealing | Out of scope for the contract | Requires benchmarks, reputation, and possibly stake |

### Privacy

The ledger exposes both parties' addresses, amounts, fees, and timing. Job names, dataset locations, and image names must not appear on-chain. `terms_hash` must include a random salt so that common offers cannot be guessed from it.

This contract does not protect the renter's data or model from the provider, nor the provider's host from a malicious container. Both need a separate decision before untrusted users can join.

## Events

Each event includes a version and the session ID, except contract-wide events.

| Event | Main fields |
| :--- | :--- |
| `session_opened` | renter, provider, signer, deposit, expires_at, terms_hash, fee_bps |
| `session_topped_up` | amount, deposit, expires_at |
| `session_claimed` | cumulative, provider_amount, fee_amount |
| `session_closing` | refund_available_at |
| `session_closed` | claimed |
| `session_refunded` | amount |
| `fees_withdrawn`, `fee_updated`, `paused`, `unpaused`, `admin_transferred` | Old and new values, or the amount |

The backend must follow events with a persisted ledger cursor and handle them idempotently. The existing backend indexer does not read the chain and cannot be used for this. Contract state is authoritative whenever it disagrees with the database.

## Required tests

- [ ] The worked example settles to the exact amounts shown above.
- [ ] Property tests cover invariants 1–4 over random sequences of calls and several concurrent sessions.
- [ ] One claim and many small claims for the same total produce the same fee.
- [ ] Vouchers fail with the wrong domain, network, contract, session, signer, or amount.
- [ ] Equal, lower, and over-deposit totals fail.
- [ ] Refund timing is tested one second before, at, and after each deadline.
- [ ] `claim` and `refund` are tested in both orders after the deadline.
- [ ] Every exit works while deposits are paused and after a fee change.
- [ ] A missing trustline or deauthorized account for the renter, provider, and treasury behaves as documented.
- [ ] TTL is asserted after each write, and an archived session is restored and refunded.
- [ ] An existing ID cannot be opened again, including after refund and archival.
- [ ] Authorization is tested with real signatures on Testnet, not only mocked authorization.

## Implementation plan

Each slice should be reviewable on its own, at roughly 300 changed lines or fewer.

| Slice | Scope |
| :--- | :--- |
| 1 | Contract skeleton, constructor, types, errors, `open`, TTL helpers |
| 2 | Voucher encoding, test vectors, `claim`, fee accounting |
| 3 | `close`, `start_close`, `refund`, `top_up` |
| 4 | Pause, fee changes, admin transfer, `withdraw_fees` |
| 5 | Property tests and adversarial tests |
| 6 | Testnet deployment and end-to-end script with real signatures |

## Mainnet gates

- [ ] External audit completed and findings resolved.
- [ ] Legal review of holding user funds in escrow. ADR 0002 deliberately avoided custody of creator funds, and this design changes that position.
- [ ] Admin and treasury are separate multisig accounts.
- [ ] A monitored relayer redeems vouchers and alerts on `session_closing`.
- [ ] The existing Mainnet release checklist is updated for this contract.

## Consequences

**Benefits**

- Neither side trusts the other with the value of the whole job.
- Refunds do not depend on the platform being online.
- The platform never controls session funds.

**Costs**

- Both sides must run software that signs, stores, and redeems vouchers correctly.
- A provider that loses its latest voucher can redeem only an earlier one.
- Bad compute is limited by detection and stopping, not reimbursed.
- With no upgrade path, a serious defect requires a new instance and a migration of new sessions.

## Approved values

1. **Signing key:** a renter-run client for the MVP. Long jobs need it to stay online.
2. **Challenge window:** 24 hours.
3. **Pilot limits and fee:** 100 USDC maximum deposit and a 10% fee.

## Out of scope

Provider stake and slashing, reputation, proof of compute, multi-provider jobs, assets other than USDC, fiat payments, and container isolation.

## References

- [Stellar MPP channel guide](https://developers.stellar.org/docs/build/agentic-payments/mpp/channel-guide)
- [Reference one-way channel contract](https://github.com/stellar-experimental/one-way-channel)
- [Trustless Work escrow types](https://docs.trustlesswork.com/trustless-work/introduction/technology-overview/escrow-types)
- [Soroban state archival](https://developers.stellar.org/docs/learn/fundamentals/contract-development/storage/state-archival)
- [Stellar Asset Contract](https://developers.stellar.org/docs/tokens/stellar-asset-contract)
- [`ed25519_verify` in soroban-sdk 25.3.0](https://docs.rs/soroban-sdk/25.3.0/soroban_sdk/crypto/struct.Crypto.html)
