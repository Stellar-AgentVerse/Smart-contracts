use soroban_sdk::{contracterror, contracttype, Address, BytesN};

#[contracterror]
#[derive(Copy, Clone, Debug, Eq, PartialEq, PartialOrd, Ord)]
#[repr(u32)]
pub enum RouterError {
    InvalidConfig = 1,
    InvalidProvider = 2,
    DepositOutOfRange = 3,
    FeeMismatch = 4,
    SessionNotFound = 5,
    NothingToClaim = 6,
    NoFeesAccrued = 7,
}

/// Fixed at construction. Amounts are in USDC base units (7 decimals).
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Config {
    pub usdc: Address,
    pub treasury: Address,
    /// Ledgers a provider has to redeem after the renter starts closing.
    pub refund_waiting_period: u32,
    pub min_deposit: i128,
    /// Checked on `open` only. Renters can top up a channel directly.
    pub max_deposit: i128,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Session {
    pub renter: Address,
    pub provider: Address,
    /// Rate at opening. Later fee changes do not affect the session.
    pub fee_bps: u32,
    /// Salted commitment to the off-chain offer. Not interpreted on-chain.
    pub terms_hash: BytesN<32>,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum DataKey {
    Config,
    FeeBps,
    AccruedFees,
    /// Keyed by channel address. Only channels deployed by the router exist here.
    Session(Address),
}
