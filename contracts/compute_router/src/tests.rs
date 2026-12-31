extern crate std;

use ed25519_dalek::{Signer, SigningKey};
use soroban_sdk::{
    testutils::{
        storage::{Instance as _, Persistent as _},
        Address as _, Events as _, IssuerFlags, Ledger, MockAuth, MockAuthInvoke,
        StellarAssetIssuer,
    },
    token::{StellarAssetClient, TokenClient},
    xdr::ToXdr,
    Address, BytesN, Env, Event, IntoVal,
};

use crate::{
    channel,
    contract::{CHANNEL_WASM_HASH, TTL_EXTEND_TO},
    events::SessionClaimed,
    types::DataKey,
    ComputeRouter, ComputeRouterClient, Config, RouterError, Session,
};

const USDC: i128 = 10_000_000;
const WINDOW: u32 = 17_280;

struct Ctx {
    env: Env,
    router: ComputeRouterClient<'static>,
    usdc: TokenClient<'static>,
    usdc_admin: StellarAssetClient<'static>,
    issuer: StellarAssetIssuer,
    renter: Address,
    provider: Address,
    treasury: Address,
    key: SigningKey,
}

impl Ctx {
    fn new() -> Self {
        let env = Env::default();
        env.mock_all_auths();
        let asset = env.register_stellar_asset_contract_v2(Address::generate(&env));
        let usdc = TokenClient::new(&env, &asset.address());
        let usdc_admin = StellarAssetClient::new(&env, &asset.address());
        let (renter, provider, treasury) = (
            Address::generate(&env),
            Address::generate(&env),
            Address::generate(&env),
        );
        usdc_admin.mint(&renter, &(1_000 * USDC));
        env.deployer().upload_contract_wasm(channel::WASM);
        let config = Config {
            usdc: usdc.address.clone(),
            treasury: treasury.clone(),
            refund_waiting_period: WINDOW,
            min_deposit: USDC,
            max_deposit: 100 * USDC,
        };
        let id = env.register(ComputeRouter, (config, 1_000u32));
        Self {
            router: ComputeRouterClient::new(&env, &id),
            issuer: asset.issuer(),
            key: SigningKey::from_bytes(&[7; 32]),
            env,
            usdc,
            usdc_admin,
            renter,
            provider,
            treasury,
        }
    }

    fn bytes(&self, fill: u8) -> BytesN<32> {
        BytesN::from_array(&self.env, &[fill; 32])
    }

    fn signer(&self) -> BytesN<32> {
        BytesN::from_array(&self.env, &self.key.verifying_key().to_bytes())
    }

    fn open_with_salt(&self, deposit: i128, salt: u8) -> Address {
        self.router.open(
            &self.renter,
            &self.provider,
            &self.signer(),
            &deposit,
            &self.bytes(9),
            &1_000,
            &self.bytes(salt),
        )
    }

    fn open(&self, deposit: i128) -> Address {
        self.open_with_salt(deposit, 0)
    }

    fn channel(&self, id: &Address) -> channel::Client<'static> {
        channel::Client::new(&self.env, id)
    }

    fn sign_with(&self, key: &SigningKey, channel: &Address, amount: i128) -> BytesN<64> {
        let payload = self.channel(channel).prepare_commitment(&amount);
        let signature = key.sign(payload.to_buffer::<256>().as_slice());
        BytesN::from_array(&self.env, &signature.to_bytes())
    }

    fn sign(&self, channel: &Address, amount: i128) -> BytesN<64> {
        self.sign_with(&self.key, channel, amount)
    }

    fn claim(&self, channel: &Address, amount: i128) {
        self.router
            .claim(channel, &amount, &self.sign(channel, amount));
    }

    fn advance(&self, ledgers: u32) {
        self.env.ledger().with_mut(|l| l.sequence_number += ledgers);
    }

    fn balances(&self) -> (i128, i128, i128) {
        (
            self.usdc.balance(&self.renter),
            self.usdc.balance(&self.provider),
            self.usdc.balance(&self.router.address),
        )
    }
}

// --- Configuration ---

#[test]
fn compiled_hash_matches_vendored_wasm() {
    let env = Env::default();
    let hash = env.deployer().upload_contract_wasm(channel::WASM);
    assert_eq!(hash.to_array(), CHANNEL_WASM_HASH);
}

#[test]
fn constructor_rejects_invalid_config() {
    let c = Ctx::new();
    let valid = c.router.config();
    let register = |config: Config, fee: u32| {
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            c.env.register(ComputeRouter, (config, fee))
        }))
        .is_ok()
    };
    assert!(register(valid.clone(), 2_000));
    assert!(!register(valid.clone(), 2_001));
    let mut bad = valid.clone();
    bad.refund_waiting_period = 0;
    assert!(!register(bad, 1_000));
    let mut bad = valid.clone();
    bad.min_deposit = 0;
    assert!(!register(bad, 1_000));
    let mut bad = valid;
    bad.max_deposit = bad.min_deposit - 1;
    assert!(!register(bad, 1_000));
}

// --- Opening ---

#[test]
fn open_deploys_a_funded_channel_with_pinned_settings() {
    let c = Ctx::new();
    let id = c.open(50 * USDC);
    let channel = c.channel(&id);
    assert_eq!(channel.token(), c.usdc.address);
    assert_eq!(channel.from(), c.renter);
    assert_eq!(channel.to(), c.router.address);
    assert_eq!(channel.refund_waiting_period(), WINDOW);
    assert_eq!(channel.balance(), 50 * USDC);
    assert_eq!(
        c.router.session(&id),
        Session {
            renter: c.renter.clone(),
            provider: c.provider.clone(),
            fee_bps: 1_000,
            terms_hash: c.bytes(9),
        }
    );
    assert_eq!(c.balances(), (950 * USDC, 0, 0));
}

#[test]
fn open_needs_only_the_renters_exact_authorization() {
    let c = Ctx::new();
    // Predict the channel address, which the authorization tree must name.
    let salt = c.bytes(3);
    let preimage = (c.renter.clone(), salt.clone()).to_xdr(&c.env);
    let deploy_salt: BytesN<32> = c.env.crypto().sha256(&preimage).into();
    let id = c
        .env
        .deployer()
        .with_address(c.router.address.clone(), deploy_salt)
        .deployed_address();
    let (terms, signer, amount) = (c.bytes(9), c.signer(), 50 * USDC);
    let open = || {
        c.router.try_open(
            &c.renter,
            &c.provider,
            &signer,
            &amount,
            &terms,
            &1_000,
            &salt,
        )
    };

    c.env.set_auths(&[]);
    assert!(open().is_err());

    c.env.mock_auths(&[MockAuth {
        address: &c.renter,
        invoke: &MockAuthInvoke {
            contract: &c.router.address,
            fn_name: "open",
            args: (
                &c.renter,
                &c.provider,
                &signer,
                amount,
                &terms,
                1_000u32,
                &salt,
            )
                .into_val(&c.env),
            sub_invokes: &[MockAuthInvoke {
                contract: &id,
                fn_name: "__constructor",
                args: (
                    &c.usdc.address,
                    &c.renter,
                    &signer,
                    &c.router.address,
                    amount,
                    WINDOW,
                )
                    .into_val(&c.env),
                sub_invokes: &[MockAuthInvoke {
                    contract: &c.usdc.address,
                    fn_name: "transfer",
                    args: (&c.renter, &id, amount).into_val(&c.env),
                    sub_invokes: &[],
                }],
            }],
        },
    }]);
    assert_eq!(open(), Ok(Ok(id)));
}

#[test]
fn open_rejects_bad_terms() {
    let c = Ctx::new();
    let try_open = |provider: &Address, deposit: i128, fee: u32| {
        c.router
            .try_open(
                &c.renter,
                provider,
                &c.signer(),
                &deposit,
                &c.bytes(9),
                &fee,
                &c.bytes(0),
            )
            .err()
    };
    let out_of_range = Some(Ok(RouterError::DepositOutOfRange));
    assert_eq!(try_open(&c.provider, USDC - 1, 1_000), out_of_range);
    assert_eq!(try_open(&c.provider, 100 * USDC + 1, 1_000), out_of_range);
    assert_eq!(
        try_open(&c.provider, USDC, 999),
        Some(Ok(RouterError::FeeMismatch))
    );
    assert_eq!(
        try_open(&c.router.address, USDC, 1_000),
        Some(Ok(RouterError::InvalidProvider))
    );
    assert_eq!(try_open(&c.provider, USDC, 1_000), None);
}

#[test]
fn salt_is_single_use_per_renter() {
    let c = Ctx::new();
    let first = c.open(USDC);
    let retry = c.router.try_open(
        &c.renter,
        &c.provider,
        &c.signer(),
        &USDC,
        &c.bytes(9),
        &1_000,
        &c.bytes(0),
    );
    assert!(retry.is_err());
    assert_eq!(c.usdc.balance(&c.renter), 999 * USDC);

    let other = Address::generate(&c.env);
    c.usdc_admin.mint(&other, &USDC);
    let second = c.router.open(
        &other,
        &c.provider,
        &c.signer(),
        &USDC,
        &c.bytes(9),
        &1_000,
        &c.bytes(0),
    );
    assert_ne!(first, second);
}

// --- Settlement ---

#[test]
fn worked_example_from_the_adr() {
    let c = Ctx::new();
    let id = c.open(50 * USDC);
    c.claim(&id, 5 * USDC);
    c.router.close(&id, &(12 * USDC), &c.sign(&id, 12 * USDC));
    assert_eq!(c.usdc.balance(&c.provider), 108_000_000);
    assert_eq!(c.usdc.balance(&c.renter), 950 * USDC + 380_000_000);
    assert_eq!(c.router.accrued_fees(), 12_000_000);
    assert_eq!(c.usdc.balance(&id), 0);

    c.env.set_auths(&[]);
    assert_eq!(c.router.withdraw_fees(), 12_000_000);
    assert_eq!(c.usdc.balance(&c.treasury), 12_000_000);
    assert_eq!(c.balances().2, 0);
    assert_eq!(
        c.router.try_withdraw_fees(),
        Err(Ok(RouterError::NoFeesAccrued))
    );
}

#[test]
fn splitting_claims_does_not_change_the_fee() {
    let c = Ctx::new();
    let many = c.open_with_salt(USDC, 1);
    for total in [1, 9, 10, 11, 19, 27, 104, 999] {
        c.claim(&many, total);
    }
    assert_eq!(c.router.accrued_fees(), 99);
    let once = c.open_with_salt(USDC, 2);
    c.claim(&once, 999);
    assert_eq!(c.router.accrued_fees(), 198);
    assert_eq!(c.usdc.balance(&c.provider), 1_800);
}

#[test]
fn anyone_can_relay_a_claim_but_funds_go_to_the_provider() {
    let c = Ctx::new();
    let id = c.open(10 * USDC);
    let signature = c.sign(&id, 4 * USDC);
    c.env.set_auths(&[]);
    c.router.claim(&id, &(4 * USDC), &signature);
    assert_eq!(c.usdc.balance(&c.provider), 36_000_000);
}

#[test]
fn channel_cannot_be_settled_around_the_router() {
    let c = Ctx::new();
    let id = c.open(10 * USDC);
    let signature = c.sign(&id, USDC);
    c.env.set_auths(&[]);
    assert!(c.channel(&id).try_settle(&USDC, &signature).is_err());
    assert!(c.channel(&id).try_close(&USDC, &signature).is_err());
}

#[test]
fn invalid_vouchers_pay_nothing() {
    let c = Ctx::new();
    let a = c.open_with_salt(10 * USDC, 1);
    let b = c.open_with_salt(10 * USDC, 2);
    let try_claim =
        |amount: i128, signature: &BytesN<64>| c.router.try_claim(&a, &amount, signature).is_err();
    let wrong_key = SigningKey::from_bytes(&[8; 32]);
    assert!(try_claim(USDC, &c.sign_with(&wrong_key, &a, USDC)));
    assert!(try_claim(USDC, &c.sign(&b, USDC)));
    assert!(try_claim(2 * USDC, &c.sign(&a, USDC)));
    assert!(try_claim(11 * USDC, &c.sign(&a, 11 * USDC)));
    let on_testnet = c.sign(&a, USDC);
    let network = c.env.ledger().network_id().to_array();
    c.env.ledger().with_mut(|l| l.network_id = [1; 32]);
    assert!(try_claim(USDC, &on_testnet));
    c.env.ledger().with_mut(|l| l.network_id = network);
    assert_eq!(c.balances(), (980 * USDC, 0, 0));

    c.claim(&a, 3 * USDC);
    for stale in [3 * USDC, 2 * USDC, 0] {
        assert_eq!(
            c.router.try_claim(&a, &stale, &c.sign(&a, stale)),
            Err(Ok(RouterError::NothingToClaim))
        );
    }
}

#[test]
fn unregistered_channels_are_rejected() {
    let c = Ctx::new();
    // A real channel that names the router as recipient but was not opened by it.
    c.env.mock_all_auths_allowing_non_root_auth();
    let rogue = c.env.register(
        channel::WASM,
        (
            &c.usdc.address,
            &c.renter,
            &c.signer(),
            &c.router.address,
            10 * USDC,
            WINDOW,
        ),
    );
    let signature = c.sign(&rogue, USDC);
    let not_found = Err(Ok(RouterError::SessionNotFound));
    assert_eq!(c.router.try_claim(&rogue, &USDC, &signature), not_found);
    assert_eq!(c.router.try_close(&rogue, &USDC, &signature), not_found);
}

#[test]
fn claim_event_reports_the_split() {
    let c = Ctx::new();
    let id = c.open(10 * USDC);
    c.claim(&id, 2 * USDC);
    c.claim(&id, 5 * USDC);
    let expected = SessionClaimed {
        channel: id.clone(),
        cumulative: 5 * USDC,
        provider_amount: 27_000_000,
        fee_amount: 3_000_000,
    };
    assert_eq!(
        c.env
            .events()
            .all()
            .filter_by_contract(&c.router.address)
            .events(),
        [expected.to_xdr(&c.env, &c.router.address)]
    );
}

// --- Closing ---

#[test]
fn close_requires_the_provider() {
    let c = Ctx::new();
    let id = c.open(10 * USDC);
    let signature = c.sign(&id, USDC);
    c.env.set_auths(&[]);
    assert!(c.router.try_close(&id, &USDC, &signature).is_err());
    c.env.mock_auths(&[MockAuth {
        address: &c.provider,
        invoke: &MockAuthInvoke {
            contract: &c.router.address,
            fn_name: "close",
            args: (&id, USDC, &signature).into_val(&c.env),
            sub_invokes: &[],
        },
    }]);
    c.router.close(&id, &USDC, &signature);
    assert_eq!(c.usdc.balance(&c.provider), 9_000_000);
}

#[test]
fn provider_declines_with_a_zero_voucher() {
    let c = Ctx::new();
    let id = c.open(10 * USDC);
    c.router.close(&id, &0, &c.sign(&id, 0));
    assert_eq!(c.balances(), (1_000 * USDC, 0, 0));
}

#[test]
fn renter_exits_without_the_router_after_the_window() {
    let c = Ctx::new();
    let id = c.open(10 * USDC);
    c.channel(&id).close_start();
    c.claim(&id, 2 * USDC);
    c.advance(WINDOW - 1);
    assert!(c.channel(&id).try_refund().is_err());
    c.advance(1);
    // Still redeemable until the refund executes.
    c.claim(&id, 3 * USDC);
    c.channel(&id).refund();
    assert_eq!(c.usdc.balance(&c.renter), 997 * USDC);
    let late = c.router.try_claim(&id, &(4 * USDC), &c.sign(&id, 4 * USDC));
    assert!(late.is_err());
    assert_eq!(c.usdc.balance(&c.provider), 27_000_000);
}

// --- Deauthorized accounts ---

#[test]
fn a_blocked_account_does_not_block_the_others() {
    let c = Ctx::new();
    c.issuer.set_flag(IssuerFlags::RevocableFlag);
    let id = c.open(10 * USDC);

    c.usdc_admin.set_authorized(&c.provider, &false);
    let signature = c.sign(&id, USDC);
    assert!(c.router.try_claim(&id, &USDC, &signature).is_err());
    assert_eq!(c.channel(&id).withdrawn(), 0);
    assert_eq!(c.router.accrued_fees(), 0);
    c.usdc_admin.set_authorized(&c.provider, &true);

    c.usdc_admin.set_authorized(&c.treasury, &false);
    c.claim(&id, USDC);
    assert!(c.router.try_withdraw_fees().is_err());
    assert_eq!(c.router.accrued_fees(), 1_000_000);

    c.usdc_admin.set_authorized(&c.renter, &false);
    c.router.close(&id, &(2 * USDC), &c.sign(&id, 2 * USDC));
    assert_eq!(c.usdc.balance(&c.provider), 18_000_000);
    assert_eq!(c.usdc.balance(&id), 8 * USDC);
    c.usdc_admin.set_authorized(&c.renter, &true);
    c.channel(&id).refund();
    assert_eq!(c.usdc.balance(&c.renter), 998 * USDC);
}

// --- Storage lifetime ---

#[test]
fn activity_extends_router_session_and_channel_ttl() {
    let c = Ctx::new();
    let id = c.open(10 * USDC);
    let ttls = || {
        let session = DataKey::Session(id.clone());
        let (router, record) = c.env.as_contract(&c.router.address, || {
            (
                c.env.storage().instance().get_ttl(),
                c.env.storage().persistent().get_ttl(&session),
            )
        });
        let channel = c
            .env
            .as_contract(&id, || c.env.storage().instance().get_ttl());
        [router, record, channel]
    };
    assert_eq!(ttls(), [TTL_EXTEND_TO; 3]);
    c.advance(TTL_EXTEND_TO / 2);
    c.claim(&id, USDC);
    assert_eq!(ttls(), [TTL_EXTEND_TO; 3]);
}

// --- Invariants ---

#[test]
fn random_sequences_conserve_funds() {
    let mut seed: u64 = 0x5EED;
    let mut next = |bound: i128| {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        i128::from(seed >> 33) % bound
    };
    for _ in 0..12 {
        let c = Ctx::new();
        let ids = [1u8, 2, 3].map(|salt| c.open_with_salt(USDC + next(50 * USDC), salt));
        for _ in 0..12 {
            let id = &ids[next(3) as usize];
            let channel = c.channel(id);
            let amount = next(channel.deposited() + 1);
            let signature = c.sign(id, amount);
            let before = channel.withdrawn();
            match next(6) {
                0 => {
                    let _ = c.router.try_close(id, &amount, &signature);
                }
                1 => {
                    let _ = channel.try_close_start();
                    c.advance(WINDOW / 2);
                }
                2 => {
                    let _ = channel.try_refund();
                }
                3 => {
                    let _ = c.router.try_withdraw_fees();
                }
                _ => {
                    let _ = c.router.try_claim(id, &amount, &signature);
                }
            }
            assert!(channel.withdrawn() >= before);
            assert_eq!(c.balances().2, c.router.accrued_fees());
            let held: i128 = ids.iter().map(|id| c.usdc.balance(id)).sum();
            let (renter, provider, router) = c.balances();
            let treasury = c.usdc.balance(&c.treasury);
            assert_eq!(renter + provider + router + treasury + held, 1_000 * USDC);
            let fees: i128 = ids
                .iter()
                .map(|id| c.channel(id).withdrawn() * 1_000 / 10_000)
                .sum();
            assert_eq!(router + treasury, fees);
        }
    }
}
