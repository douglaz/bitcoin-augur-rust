//! Estimates Bitcoin transaction fees from the history of a mempool.
//!
//! This is the method of Block's Augur 0.3.3: it measures how much weight arrives at each fee rate,
//! and finds the lowest fee rate that gets mined in time at a given confidence. [`FeeEstimator`]
//! does that for snapshots of a mempool, and its documentation has an example.
//!
//! The quotes equal those of Block's version, except where that can't be right. Whether
//! transactions at these fees confirm in time has not been tested.

/// The examples in the README are tested too.
#[cfg(doctest)]
#[doc = include_str!("../../README.md")]
struct Readme;

// Public modules
pub mod error;

// Data structures
mod fee_estimate;
mod fee_estimator;
mod mempool_snapshot;
mod mempool_transaction;

// Internal implementation modules
pub(crate) mod internal;

// Public exports
pub use error::{AugurError, Result};
pub use fee_estimate::{BlockTarget, FeeEstimate, OrderedFloat};
pub use fee_estimator::{FeeEstimator, PreparedHistory};
pub use mempool_snapshot::MempoolSnapshot;
pub use mempool_transaction::{MempoolTransaction, WU_PER_BYTE};
