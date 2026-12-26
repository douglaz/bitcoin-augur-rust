use bitcoin_augur::{BlockTarget, FeeEstimate};
use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Response format for fee estimation API matching Kotlin implementation
#[derive(Debug, Serialize, Deserialize)]
pub struct FeeEstimateResponse {
    /// ISO 8601 formatted timestamp of when the mempool was last updated
    #[serde(rename = "mempool_update_time")]
    pub mempool_update_time: String,

    /// The network of the snapshots, in the words of Bitcoin Core: `main`, `signet` and so on
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub network: Option<String>,

    /// Map of block targets to their probability estimates
    pub estimates: BTreeMap<String, BlockTargetResponse>,

    /// Present and true when no recent collection has succeeded, see `/health`
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub stale: bool,
}

/// Block target with probability-based fee estimates
#[derive(Debug, Serialize, Deserialize)]
pub struct BlockTargetResponse {
    /// Map of probability percentages to fee rates
    pub probabilities: BTreeMap<String, ProbabilityResponse>,
}

/// Fee rate for a specific probability
#[derive(Debug, Serialize, Deserialize)]
pub struct ProbabilityResponse {
    /// Fee rate in satoshis per virtual byte
    #[serde(rename = "fee_rate")]
    pub fee_rate: f64,
}

/// Transform internal FeeEstimate to API response format
pub fn transform_fee_estimate(
    estimate: FeeEstimate,
    network: Option<&str>,
    stale: bool,
) -> FeeEstimateResponse {
    let estimates = estimate
        .estimates
        .into_iter()
        .map(|(block_num, target)| {
            let block_key = block_num.to_string();
            let probabilities = transform_block_target(target);
            (block_key, BlockTargetResponse { probabilities })
        })
        .collect();

    FeeEstimateResponse {
        mempool_update_time: format_timestamp(estimate.timestamp),
        network: network.map(str::to_string),
        estimates,
        stale,
    }
}

/// Transform internal BlockTarget to API format
fn transform_block_target(target: BlockTarget) -> BTreeMap<String, ProbabilityResponse> {
    target
        .probabilities
        .into_iter()
        .map(|(prob, fee_rate)| {
            // Format probability with 2 decimal places (e.g., "0.95")
            let prob_key = format!("{:.2}", prob.0);

            // Format fee rate with 4 decimal places, matching Kotlin
            let formatted_fee_rate = format!("{:.4}", fee_rate)
                .parse::<f64>()
                .unwrap_or(fee_rate);

            (
                prob_key,
                ProbabilityResponse {
                    fee_rate: formatted_fee_rate,
                },
            )
        })
        .collect()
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
