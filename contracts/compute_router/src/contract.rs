use soroban_sdk::{
    assert_with_error, contract, contractimpl, token, xdr::ToXdr, Address, BytesN, Env,
};

use crate::{
    channel,
    events::{FeesWithdrawn, SessionClaimed, SessionClosed, SessionOpened},
    types::{Config, DataKey, RouterError, Session},
};

/// Hash of `vendor/one-way-channel/channel.wasm`. Every session runs this code.
pub const CHANNEL_WASM_HASH: [u8; 32] = [
    0x53, 0x03, 0xdd, 0xca, 0x38, 0x1c, 0x2c, 0x0d, 0x4e, 0x79, 0x91, 0xa5, 0xe1, 0xe1, 0xa7, 0xe2,
    0x7d, 0x52, 0xa6, 0xde, 0x75, 0x93, 0x56, 0x45, 0x06, 0xc2, 0xbf, 0xee, 0x7f, 0xf8, 0x7a, 0x0d,
];

const BPS_DENOMINATOR: i128 = 10_000;
const MAX_FEE_BPS: u32 = 2_000;

/// Assumes 5-second ledgers. Faster ledgers shorten the real time covered.
const DAY_IN_LEDGERS: u32 = 17_280;
const TTL_THRESHOLD: u32 = 60 * DAY_IN_LEDGERS;
pub const TTL_EXTEND_TO: u32 = 90 * DAY_IN_LEDGERS;

#[contract]
pub struct ComputeRouter;

#[contractimpl]
impl ComputeRouter {
    pub fn __constructor(e: &Env, config: Config, fee_bps: u32) {
        let valid = fee_bps <= MAX_FEE_BPS
            && config.refund_waiting_period > 0
            && config.min_deposit > 0
            && config.max_deposit >= config.min_deposit;
        assert_with_error!(e, valid, RouterError::InvalidConfig);
        e.storage().instance().set(&DataKey::Config, &config);
        e.storage().instance().set(&DataKey::FeeBps, &fee_bps);
    }

    /// Deploys and funds a channel for a new session, and returns its address.
    ///
    /// `signer` is the ed25519 key that signs vouchers. It must be used for
    /// this session only and must never be available to the provider.
    /// Each `(renter, salt)` pair can be used once, so retries are safe.
    ///
    /// Auth: `renter`, including the nested deposit transfer.
    #[allow(clippy::too_many_arguments)]
    pub fn open(
        e: &Env,
        renter: Address,
        provider: Address,
        signer: BytesN<32>,
        deposit: i128,
        terms_hash: BytesN<32>,
        expected_fee_bps: u32,
        salt: BytesN<32>,
    ) -> Result<Address, RouterError> {
        renter.require_auth();

        let config = Self::config(e);
        let fee_bps = Self::fee_bps(e);
        let router = e.current_contract_address();
        if provider == router {
            return Err(RouterError::InvalidProvider);
        }
        if deposit < config.min_deposit || deposit > config.max_deposit {
            return Err(RouterError::DepositOutOfRange);
        }
        if expected_fee_bps != fee_bps {
            return Err(RouterError::FeeMismatch);
        }

        let preimage = (renter.clone(), salt).to_xdr(e);
        let deploy_salt: BytesN<32> = e.crypto().sha256(&preimage).into();
        let channel = e.deployer().with_current_contract(deploy_salt).deploy_v2(
            BytesN::from_array(e, &CHANNEL_WASM_HASH),
            (
                config.usdc,
                renter.clone(),
                signer.clone(),
                router,
                deposit,
                config.refund_waiting_period,
            ),
        );

        let session = Session {
            renter: renter.clone(),
            provider: provider.clone(),
            fee_bps,
            terms_hash: terms_hash.clone(),
        };
        let key = DataKey::Session(channel.clone());
        e.storage().persistent().set(&key, &session);
        Self::extend_ttl(e, &channel);

        SessionOpened {
            channel: channel.clone(),
            renter,
            provider,
            signer,
            deposit,
            fee_bps,
            terms_hash,
        }
        .publish(e);
        Ok(channel)
    }

    /// Redeems a voucher for the total owed so far.
    ///
    /// Auth: none beyond the voucher signature. Anyone can relay it, because
    /// funds only go to the session's provider and to accrued fees.
    pub fn claim(
        e: &Env,
        channel: Address,
        cumulative: i128,
        signature: BytesN<64>,
    ) -> Result<(), RouterError> {
        let session = Self::session(e, channel.clone())?;
        let client = channel::Client::new(e, &channel);
        let before = client.withdrawn();
        if cumulative <= before {
            return Err(RouterError::NothingToClaim);
        }
        client.settle(&cumulative, &signature);
        Self::distribute(e, &channel, &session, before, client.withdrawn());
        Self::extend_ttl(e, &channel);
        Ok(())
    }

    /// Redeems a final voucher and returns the unused deposit to the renter.
    ///
    /// A zero voucher declines a session. If the renter cannot receive funds,
    /// the provider is still paid and the renter can later call `refund` on
    /// the channel.
    ///
    /// Auth: the session's provider.
    pub fn close(
        e: &Env,
        channel: Address,
        cumulative: i128,
        signature: BytesN<64>,
    ) -> Result<(), RouterError> {
        let session = Self::session(e, channel.clone())?;
        session.provider.require_auth();
        let client = channel::Client::new(e, &channel);
        let before = client.withdrawn();
        client.close(&cumulative, &signature);
        let after = client.withdrawn();
        Self::distribute(e, &channel, &session, before, after);
        Self::extend_ttl(e, &channel);
        SessionClosed {
            channel,
            cumulative: after,
        }
        .publish(e);
        Ok(())
    }

    /// Sends all accrued fees to the treasury and returns the amount.
    ///
    /// Auth: none, because the treasury is fixed.
    pub fn withdraw_fees(e: &Env) -> Result<i128, RouterError> {
        let amount = Self::accrued_fees(e);
        if amount == 0 {
            return Err(RouterError::NoFeesAccrued);
        }
        let Config { usdc, treasury, .. } = Self::config(e);
        e.storage().instance().set(&DataKey::AccruedFees, &0i128);
        token::Client::new(e, &usdc).transfer(&e.current_contract_address(), &treasury, &amount);
        e.storage()
            .instance()
            .extend_ttl(TTL_THRESHOLD, TTL_EXTEND_TO);
        FeesWithdrawn { treasury, amount }.publish(e);
        Ok(amount)
    }

    pub fn config(e: &Env) -> Config {
        e.storage().instance().get(&DataKey::Config).unwrap()
    }

    /// Fee rate for new sessions.
    pub fn fee_bps(e: &Env) -> u32 {
        e.storage().instance().get(&DataKey::FeeBps).unwrap()
    }

    pub fn accrued_fees(e: &Env) -> i128 {
        e.storage()
            .instance()
            .get(&DataKey::AccruedFees)
            .unwrap_or(0)
    }

    pub fn session(e: &Env, channel: Address) -> Result<Session, RouterError> {
        e.storage()
            .persistent()
            .get(&DataKey::Session(channel))
            .ok_or(RouterError::SessionNotFound)
    }
}

impl ComputeRouter {
    /// Splits what the channel just paid the router between the provider and
    /// accrued fees. Fees come from cumulative totals, so splitting a payment
    /// across claims cannot change them.
    fn distribute(e: &Env, channel: &Address, session: &Session, before: i128, after: i128) {
        if after == before {
            return;
        }
        let fee_on = |total: i128| total * i128::from(session.fee_bps) / BPS_DENOMINATOR;
        let fee_amount = fee_on(after) - fee_on(before);
        let provider_amount = after - before - fee_amount;

        let accrued = Self::accrued_fees(e) + fee_amount;
        e.storage().instance().set(&DataKey::AccruedFees, &accrued);
        if provider_amount > 0 {
            token::Client::new(e, &Self::config(e).usdc).transfer(
                &e.current_contract_address(),
                &session.provider,
                &provider_amount,
            );
        }
        SessionClaimed {
            channel: channel.clone(),
            cumulative: after,
            provider_amount,
            fee_amount,
        }
        .publish(e);
    }

    /// The channel never extends its own lifetime, so the router does it.
    fn extend_ttl(e: &Env, channel: &Address) {
        e.storage()
            .instance()
            .extend_ttl(TTL_THRESHOLD, TTL_EXTEND_TO);
        e.storage().persistent().extend_ttl(
            &DataKey::Session(channel.clone()),
            TTL_THRESHOLD,
            TTL_EXTEND_TO,
        );
        e.deployer()
            .extend_ttl(channel.clone(), TTL_THRESHOLD, TTL_EXTEND_TO);
    }
}
