use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

/// Represents a complete fee estimate with predictions for various block targets
/// and confidence levels.
///
/// This struct contains fee rate estimates organized by confirmation target (in blocks)
/// and confidence level (as a probability between 0.0 and 1.0).
///
/// # Example
/// ```
/// use bitcoin_augur::FeeEstimate;
///
/// // Assuming you have a fee estimate from the estimator
/// # use jiff::Timestamp;
/// # use std::collections::BTreeMap;
/// # let fee_estimate = FeeEstimate::empty(Timestamp::now());
///
/// // Get fee rate for confirming within 6 blocks with 95% confidence
/// let fee_rate = fee_estimate.get_fee_rate(6, 0.95);
///
/// // Get all estimates for confirming within 6 blocks
/// let six_block_target = fee_estimate.get_estimates_for_target(6);
///
/// // Print a formatted table of all estimates
/// println!("{}", fee_estimate);
/// ```
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FeeEstimate {
    /// Map of block targets to their respective BlockTarget estimates
    pub estimates: BTreeMap<u32, BlockTarget>,

    /// The time of the newest snapshot it comes from
    #[serde(serialize_with = "crate::internal::stored_time::serialize")]
    pub timestamp: Timestamp,
}

impl FeeEstimate {
    /// Creates a new fee estimate.
    pub fn new(estimates: BTreeMap<u32, BlockTarget>, timestamp: Timestamp) -> Self {
        Self {
            estimates,
            timestamp,
        }
    }

    /// Creates an empty fee estimate with no estimates available.
    pub fn empty(timestamp: Timestamp) -> Self {
        Self {
            estimates: BTreeMap::new(),
            timestamp,
        }
    }

    /// Gets the recommended fee rate for a specific target block count and confidence level.
    ///
    /// # Arguments
    /// * `target_blocks` - The desired confirmation target in blocks
    /// * `probability` - The desired confidence level (between 0.0 and 1.0)
    ///
    /// # Returns
    /// The fee rate in sat/vB, or None if the estimate is not available
    pub fn get_fee_rate(&self, target_blocks: u32, probability: f64) -> Option<f64> {
        self.estimates
            .get(&target_blocks)
            .and_then(|target| target.get_fee_rate(probability))
    }

    /// Gets all fee rate estimates for a specific target block count.
    ///
    /// # Arguments
    /// * `target_blocks` - The desired confirmation target in blocks
    ///
    /// # Returns
    /// A BlockTarget containing fee rates for various confidence levels,
    /// or None if no estimates are available for this target
    pub fn get_estimates_for_target(&self, target_blocks: u32) -> Option<&BlockTarget> {
        self.estimates.get(&target_blocks)
    }

    /// Gets the nearest available block target to the requested target.
    ///
    /// This is useful when the exact requested block target is not available.
    ///
    /// # Arguments
    /// * `target_blocks` - The desired confirmation target in blocks
    ///
    /// # Returns
    /// The nearest available block target, or None if no estimates are available
    pub fn get_nearest_block_target(&self, target_blocks: u32) -> Option<u32> {
        if self.estimates.is_empty() {
            return None;
        }

        if self.estimates.contains_key(&target_blocks) {
            return Some(target_blocks);
        }

        self.estimates
            .keys()
            .min_by_key(|k| k.abs_diff(target_blocks))
            .copied()
    }

    /// Returns all available block targets in ascending order.
    pub fn get_available_block_targets(&self) -> Vec<u32> {
        self.estimates.keys().copied().collect()
    }

    /// Returns all available confidence levels in ascending order.
    pub fn get_available_confidence_levels(&self) -> Vec<f64> {
        let levels: BTreeSet<&OrderedFloat> = self
            .estimates
            .values()
            .flat_map(|target| target.probabilities.keys())
            .collect();
        levels.into_iter().map(|level| level.0).collect()
    }
}

impl fmt::Display for FeeEstimate {
    /// Returns a formatted string representation of the fee estimates as a table.
    ///
    /// The table shows all block targets as rows and all confidence levels as columns.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.estimates.is_empty() {
            return Ok(());
        }

        // Get all unique probabilities
        let probabilities = self.get_available_confidence_levels();

        // Header row
        write!(f, "{:10}", "Blocks")?;
        for prob in &probabilities {
            write!(f, "\t{:10}", format!("{:.1}%", prob * 100.0))?;
        }
        writeln!(f)?;

        // Data rows
        for (blocks, target) in &self.estimates {
            write!(f, "{:10}", blocks)?;
            for prob in &probabilities {
                if let Some(fee_rate) = target.get_fee_rate(*prob) {
                    write!(f, "\t{:10.4}", fee_rate)?;
                } else {
                    write!(f, "\t{:10}", "-")?;
                }
            }
            writeln!(f)?;
        }

        Ok(())
    }
}

/// Represents fee estimates for a specific block target with multiple confidence levels.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BlockTarget {
    /// The confirmation target in blocks
    pub blocks: u32,

    /// Map of confidence levels to their respective fee rates
    /// Key: probability (0.0 to 1.0)
    /// Value: fee rate in sat/vB
    pub probabilities: BTreeMap<OrderedFloat, f64>,
}

impl BlockTarget {
    /// Creates a new block target.
    pub fn new(blocks: u32, probabilities: BTreeMap<OrderedFloat, f64>) -> Self {
        Self {
            blocks,
            probabilities,
        }
    }

    /// Gets the fee rate for a specific confidence level.
    ///
    /// # Arguments
    /// * `probability` - The desired confidence level (between 0.0 and 1.0)
    ///
    /// # Returns
    /// The fee rate in sat/vB, or None if not available for this confidence level
    pub fn get_fee_rate(&self, probability: f64) -> Option<f64> {
        self.probabilities.get(&OrderedFloat(probability)).copied()
    }
}

/// A wrapper around f64 that implements Ord for use in BTreeMap.
/// NaN sorts apart from every number, so looking it up finds nothing.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(transparent)]
pub struct OrderedFloat(pub f64);

impl PartialEq for OrderedFloat {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other).is_eq()
    }
}

impl Eq for OrderedFloat {}

impl PartialOrd for OrderedFloat {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for OrderedFloat {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.0
            .partial_cmp(&other.0)
            .unwrap_or_else(|| self.0.total_cmp(&other.0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn estimate(targets: &[(u32, &[(f64, f64)])]) -> FeeEstimate {
        let target = |&(blocks, fees): &(u32, &[(f64, f64)])| {
            let fees = fees.iter().map(|&(p, fee)| (OrderedFloat(p), fee));
            (blocks, BlockTarget::new(blocks, fees.collect()))
        };
        FeeEstimate::new(targets.iter().map(target).collect(), Timestamp::now())
    }

    #[test]
    fn quotes_are_found_by_target_and_confidence() {
        let estimate = estimate(&[(3, &[(0.95, 10.0)]), (6, &[(0.5, 5.0), (0.95, 7.25)])]);
        assert_eq!(estimate.get_fee_rate(6, 0.5), Some(5.0));
        assert_eq!(estimate.get_fee_rate(6, 0.95), Some(7.25));
        for (blocks, probability) in [(6, 0.8), (3, 0.5), (9, 0.95), (6, f64::NAN)] {
            assert_eq!(estimate.get_fee_rate(blocks, probability), None);
        }
        assert_eq!(estimate.get_estimates_for_target(3).unwrap().blocks, 3);
        assert_eq!(estimate.get_available_confidence_levels(), [0.5, 0.95]);
        let table = [
            "Blocks    \t50.0%     \t95.0%     ",
            "         3\t-         \t   10.0000",
            "         6\t    5.0000\t    7.2500",
            "",
        ];
        assert_eq!(estimate.to_string(), table.join("\n"));
    }

    #[test]
    fn the_nearest_target_is_found() {
        let estimate = estimate(&[(3, &[]), (6, &[]), (12, &[])]);
        for (asked, nearest) in [(6, 6), (7, 6), (10, 12), (1, 3), (u32::MAX, 12)] {
            assert_eq!(estimate.get_nearest_block_target(asked), Some(nearest));
        }
    }

    #[test]
    fn numbers_that_are_equal_are_one_confidence_level() {
        assert!(OrderedFloat(0.0) == OrderedFloat(-0.0));
        assert!(OrderedFloat(0.5) < OrderedFloat(0.95));
        assert!(OrderedFloat(f64::NAN) != OrderedFloat(0.5));
    }
}
