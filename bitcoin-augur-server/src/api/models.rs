use bitcoin_augur::FeeEstimate;
use jiff::Timestamp;
use serde::Serialize;
use std::collections::BTreeMap;

/// Response format for fee estimation API matching Kotlin implementation
#[derive(Debug, Serialize)]
pub struct FeeEstimateResponse {
    /// ISO 8601 formatted timestamp of when the mempool was last updated
    pub mempool_update_time: String,

    /// The network of the snapshots, in the words of Bitcoin Core: `main`, `signet` and so on
    #[serde(skip_serializing_if = "Option::is_none")]
    pub network: Option<String>,

    /// Map of block targets to their probability estimates
    pub estimates: BTreeMap<u32, BlockTargetResponse>,

    /// Present and true when no recent collection has succeeded, see `/health`
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub stale: bool,
}

/// Block target with probability-based fee estimates
#[derive(Debug, Serialize)]
pub struct BlockTargetResponse {
    /// Map of probability percentages to fee rates
    pub probabilities: BTreeMap<String, ProbabilityResponse>,
}

/// Fee rate for a specific probability
#[derive(Debug, Serialize)]
pub struct ProbabilityResponse {
    /// Fee rate in satoshis per virtual byte
    pub fee_rate: f64,
}

/// Transform internal FeeEstimate to API response format
pub fn transform_fee_estimate(
    estimate: FeeEstimate,
    network: Option<&str>,
    stale: bool,
) -> FeeEstimateResponse {
    let estimates = estimate.estimates.into_iter().map(|(blocks, target)| {
        let probabilities = target.probabilities.into_iter().map(|(prob, fee_rate)| {
            // Two and four decimal places, as in Block's version
            let fee_rate = format!("{fee_rate:.4}").parse().unwrap_or(fee_rate);
            (format!("{:.2}", prob.0), ProbabilityResponse { fee_rate })
        });
        let probabilities = probabilities.collect();
        (blocks, BlockTargetResponse { probabilities })
    });

    FeeEstimateResponse {
        mempool_update_time: format_timestamp(estimate.timestamp),
        network: network.map(str::to_string),
        estimates: estimates.collect(),
        stale,
    }
}

/// Format timestamp to ISO 8601 with milliseconds and UTC timezone
fn format_timestamp(timestamp: Timestamp) -> String {
    // Format: "2025-01-20T12:00:00.000Z"
    format!("{timestamp:.3}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_are_cut_to_milliseconds() {
        let time = "2025-01-20T12:00:00.123999Z".parse().unwrap();
        assert_eq!(format_timestamp(time), "2025-01-20T12:00:00.123Z");
        let time = "2025-01-20T12:00:00Z".parse().unwrap();
        assert_eq!(format_timestamp(time), "2025-01-20T12:00:00.000Z");
    }
}
