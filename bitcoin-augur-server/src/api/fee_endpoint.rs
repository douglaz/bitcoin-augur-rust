use axum::{
    extract::{Path, State},
    Json,
};
use bitcoin_augur::FeeEstimator;
use std::sync::Arc;

use super::error::ApiError;
use super::models::{transform_fee_estimate, FeeEstimateResponse};
use crate::service::{CollectorError, MempoolCollector};

/// GET /fees - Returns current fee estimates for all block targets
pub async fn get_fees(
    State(collector): State<Arc<MempoolCollector>>,
) -> Result<Json<FeeEstimateResponse>, ApiError> {
    let latest = collector.get_latest_estimate().await;
    let (estimate, stale) = latest.ok_or(CollectorError::NoFees)?;
    Ok(Json(transform_fee_estimate(
        estimate,
        collector.network(),
        stale,
    )))
}

/// GET /fees/target/{num_blocks} - Returns fee estimates for a specific block target
pub async fn get_fee_for_target(
    Path(num_blocks): Path<f64>,
    State(collector): State<Arc<MempoolCollector>>,
) -> Result<Json<FeeEstimateResponse>, ApiError> {
    // NaN is outside every range.
    const MIN: f64 = FeeEstimator::MIN_NUM_BLOCKS;
    const MAX: f64 = FeeEstimator::MAX_BLOCK_TARGET;
    if !(MIN..=MAX).contains(&num_blocks) {
        return Err(ApiError::BadRequest(format!(
            "Invalid number of blocks: must be between {MIN} and {MAX}"
        )));
    }

    // The calculation takes the blocks of a fraction but not its inflow, so its fee can be too low.
    let blocks = num_blocks.trunc();
    let (estimate, stale) = collector.get_estimate_for_blocks(blocks).await?;
    Ok(Json(transform_fee_estimate(
        estimate,
        collector.network(),
        stale,
    )))
}
