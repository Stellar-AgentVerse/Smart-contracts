#![no_std]
//! Opens and settles metered compute sessions. Each session's deposit is held
//! by its own unmodified `one-way-channel` contract. See ADR 0003, Amendment 1.

mod contract;
mod events;
mod types;

pub use contract::{ComputeRouter, ComputeRouterClient};
pub use types::{Config, RouterError, Session};

/// Client for the vendored channel. The hash is checked at compile time.
pub mod channel {
    soroban_sdk::contractimport!(
        file = "vendor/one-way-channel/channel.wasm",
        sha256 = "5303ddca381c2c0d4e7991a5e1e1a7e27d52a6de7593564506c2bfee7ff87a0d"
    );
}

#[cfg(all(test, not(target_family = "wasm")))]
mod tests;
