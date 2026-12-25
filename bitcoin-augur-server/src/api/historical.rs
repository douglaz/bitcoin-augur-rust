use axum::{
    extract::{Query, State},
    Json,
};
use chrono::{DateTime, Duration, Utc};
use serde::Deserialize;
use std::sync::Arc;
use tracing::debug;

use super::error::ApiError;
use super::models::{transform_fee_estimate, FeeEstimateResponse};
use crate::service::MempoolCollector;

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
    let now = Utc::now();
    let time = match DateTime::from_timestamp(timestamp, 0) {
        Some(time) if time <= now => time,
        _ => return bad_request("Timestamp cannot be in the future"),
    };
    if time < now - Duration::days(365) {
        return bad_request("Timestamp is too far in the past (max 1 year)");
    }

    let estimate = collector.get_estimate_for_time(time).await?;
    if estimate.estimates.is_empty() {
        return Err(ApiError::NotFound(
            "No historical data available for the requested timestamp".to_string(),
        ));
    }
    Ok(Json(transform_fee_estimate(estimate, false)))
}
