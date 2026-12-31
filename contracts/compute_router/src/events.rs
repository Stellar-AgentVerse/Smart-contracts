use soroban_sdk::{contractevent, Address, BytesN};

#[contractevent(data_format = "map", topics = ["session_opened_v1"])]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SessionOpened {
    #[topic]
    pub channel: Address,
    #[topic]
    pub renter: Address,
    #[topic]
    pub provider: Address,
    pub signer: BytesN<32>,
    pub deposit: i128,
    pub fee_bps: u32,
    pub terms_hash: BytesN<32>,
}

#[contractevent(data_format = "map", topics = ["session_claimed_v1"])]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SessionClaimed {
    #[topic]
    pub channel: Address,
    /// Total withdrawn from the channel so far, before fees.
    pub cumulative: i128,
    pub provider_amount: i128,
    pub fee_amount: i128,
}

#[contractevent(data_format = "single-value", topics = ["session_closed_v1"])]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SessionClosed {
    #[topic]
    pub channel: Address,
    /// Total withdrawn from the channel, before fees.
    pub cumulative: i128,
}

#[contractevent(data_format = "single-value", topics = ["fees_withdrawn_v1"])]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FeesWithdrawn {
    #[topic]
    pub treasury: Address,
    pub amount: i128,
}
