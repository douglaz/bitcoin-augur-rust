//! Implementation details of the estimator, not part of the public API.
pub(crate) mod bucket_creator;
mod fee_calculator;
mod inflow_calculator;
mod snapshot_array;

pub(crate) use bucket_creator::BUCKET_MAX;
pub(crate) use fee_calculator::FeeCalculator;
pub(crate) use inflow_calculator::calculate_inflows;
pub(crate) use snapshot_array::SnapshotArray;
