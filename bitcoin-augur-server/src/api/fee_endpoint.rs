use axum::{
    extract::{Path, State},
    Json,
};
use bitcoin_augur::FeeEstimator;
use std::sync::Arc;
use tracing::{debug, info, warn};

use super::error::ApiError;
use super::models::{transform_fee_estimate, FeeEstimateResponse};
use crate::service::MempoolCollector;

/// GET /fees - Returns current fee estimates for all block targets
pub async fn get_fees(
    State(collector): State<Arc<MempoolCollector>>,
) -> Result<Json<FeeEstimateResponse>, ApiError> {
    info!("Received request for fee estimates");

    let (estimate, stale) = collector.get_latest_estimate().await.ok_or_else(|| {
        warn!("No fee estimates available yet");
        ApiError::ServiceUnavailable("No fee estimates available yet".to_string())
    })?;
    let response = transform_fee_estimate(estimate, stale);
    debug!(
        "Returning fee estimates with {count} targets",
        count = response.estimates.len()
    );
    Ok(Json(response))
}

/// GET /fees/target/{num_blocks} - Returns fee estimates for a specific block target
pub async fn get_fee_for_target(
    Path(num_blocks): Path<f64>,
    State(collector): State<Arc<MempoolCollector>>,
) -> Result<Json<FeeEstimateResponse>, ApiError> {
    // Refuse before using up a calculation. NaN is outside every range.
    const MIN: f64 = FeeEstimator::MIN_NUM_BLOCKS;
    const MAX: f64 = FeeEstimator::MAX_BLOCK_TARGET;
    if !(MIN..=MAX).contains(&num_blocks) {
        warn!("Invalid num_blocks parameter: {num_blocks}");
        return Err(ApiError::BadRequest(format!(
            "Invalid number of blocks: must be between {MIN} and {MAX}"
        )));
    }

    info!(
        "Received request for fee estimates targeting {} blocks",
        num_blocks
    );

    // Get estimate for specific block target
    let estimate = collector.get_estimate_for_blocks(num_blocks).await?;
    let stale = collector.problem().await.is_some();
    let response = transform_fee_estimate(estimate, stale);
    debug!(
        "Returning fee estimates with {} targets",
        response.estimates.len()
    );
    Ok(Json(response))
}
