use axum::{
    extract::{Query, State},
    Json,
};
use jiff::Timestamp;
use serde::Deserialize;
use std::sync::Arc;
use tracing::debug;

use super::error::ApiError;
use super::models::{transform_fee_estimate, FeeEstimateResponse};
use crate::service::MempoolCollector;

/// How far back a request may ask
const MAX_AGE_SECS: i64 = 365 * 24 * 60 * 60;

/// Query parameters for historical fee endpoint
#[derive(Debug, Deserialize)]
pub struct HistoricalQuery {
    /// Unix timestamp in seconds
    timestamp: i64,
}

/// GET /historical_fee?timestamp={unix_ts} - Returns historical fee estimates
pub async fn get_historical_fee(
    Query(HistoricalQuery { timestamp }): Query<HistoricalQuery>,
    State(collector): State<Arc<MempoolCollector>>,
) -> Result<Json<FeeEstimateResponse>, ApiError> {
    debug!("Received request for historical fee estimates at timestamp {timestamp}");

    let bad_request = |message: &str| Err(ApiError::BadRequest(message.to_string()));
    let now = Timestamp::now().as_second();
    if timestamp < now - MAX_AGE_SECS {
        return bad_request("Timestamp is too far in the past (max 1 year)");
    }
    let time = match Timestamp::from_second(timestamp) {
        Ok(time) if timestamp <= now => time,
        _ => return bad_request("Timestamp cannot be in the future"),
    };

    let (estimate, stale) = collector.get_estimate_for_time(time).await?;
    if estimate.estimates.is_empty() {
        return Err(ApiError::NotFound(
            "No historical data available for the requested timestamp".to_string(),
        ));
    }
    Ok(Json(transform_fee_estimate(
        estimate,
        collector.network(),
        stale,
    )))
}
