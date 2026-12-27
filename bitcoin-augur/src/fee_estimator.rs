use jiff::Timestamp;
use ndarray::Array1;
use std::collections::BTreeMap;
use std::time::Duration;

use crate::{
    error::{AugurError, Result},
    fee_estimate::{BlockTarget, FeeEstimate, OrderedFloat},
    internal::{calculate_inflows, dense_buckets, FeeCalculator, BUCKET_MAX},
    MempoolSnapshot,
};

/// Calculates fee estimates from snapshots of a mempool.
///
/// # Example
/// ```
/// use bitcoin_augur::{FeeEstimator, MempoolSnapshot, MempoolTransaction};
/// use jiff::Timestamp;
/// use std::time::Duration;
///
/// // Ten minutes in which 60 blocks' worth of transactions at 40 sat/vB arrived. Real history
/// // has a snapshot every 30 seconds or so, for 24 hours.
/// let start = Timestamp::now();
/// let arrived = vec![MempoolTransaction::new(400_000, 4_000_000); 600];
/// let snapshots = [
///     MempoolSnapshot::empty(850_000, start),
///     MempoolSnapshot::from_transactions(arrived, 850_000, start + Duration::from_secs(600)),
/// ];
/// let estimate = FeeEstimator::new().calculate_estimates(&snapshots, None)?;
///
/// // Not all of them fit in 6 blocks, so no fee rate up to 40 sat/vB is enough.
/// assert!(estimate.get_fee_rate(6, 0.95) > Some(40.0));
/// # Ok::<(), bitcoin_augur::AugurError>(())
/// ```
pub struct FeeEstimator {
    probabilities: Vec<f64>,
    short_term_window: Duration,
    long_term_window: Duration,
    /// The lowest bucket that counts, and the lowest one that is quoted.
    bucket_min: i32,
    calculator: FeeCalculator,
}

/// What [`FeeEstimator::prepare`] found in the snapshots. Estimates from it are cheap, for any number
/// of block targets. The default is a history without snapshots.
#[derive(Debug, Clone, Default)]
pub struct PreparedHistory(Option<Prepared>);

#[derive(Debug, Clone)]
struct Prepared {
    timestamp: Timestamp,
    mempool: Array1<f64>,
    short_inflows: Option<Array1<f64>>,
    long_inflows: Option<Array1<f64>>,
}

impl FeeEstimator {
    /// Default block targets for fee estimation (3, 6, 9, 12, 18, 24, 36, 48, 72, 96, 144 blocks).
    pub const DEFAULT_BLOCK_TARGETS: &'static [f64] = &[
        3.0, 6.0, 9.0, 12.0, 18.0, 24.0, 36.0, 48.0, 72.0, 96.0, 144.0,
    ];

    /// Default confidence levels for fee estimation (5%, 20%, 50%, 80%, 95%).
    pub const DEFAULT_PROBABILITIES: &'static [f64] = &[0.05, 0.20, 0.50, 0.80, 0.95];

    /// Default window for the short-term inflow (30 minutes).
    pub const DEFAULT_SHORT_TERM_WINDOW: Duration = Duration::from_secs(30 * 60);

    /// Default window for the long-term inflow (24 hours).
    pub const DEFAULT_LONG_TERM_WINDOW: Duration = Duration::from_secs(24 * 60 * 60);

    /// Default fee floor in sat/vB.
    pub const DEFAULT_MIN_FEE_RATE: f64 = 1.0;

    /// The shortest target [`calculate_estimates`](Self::calculate_estimates) accepts.
    pub const MIN_NUM_BLOCKS: f64 = 3.0;

    /// The longest supported block target. Up to here the 24-hour inflow gains weight against
    /// the 30-minute inflow. Beyond it the formula turns around, and past 288 blocks the weight
    /// is negative and fee rates explode or vanish.
    pub const MAX_BLOCK_TARGET: f64 = 144.0;

    /// Creates a new FeeEstimator with default settings.
    ///
    /// Default settings:
    /// - Probabilities: 5%, 20%, 50%, 80%, 95%
    /// - Block targets: 3, 6, 9, 12, 18, 24, 36, 48, 72, 96, 144
    /// - Short-term window: 30 minutes
    /// - Long-term window: 24 hours
    /// - Fee floor: 1 sat/vB
    pub fn new() -> Self {
        Self::default()
    }

    /// Creates a new FeeEstimator with custom settings.
    ///
    /// # Arguments
    /// * `probabilities` - Confidence levels (must be between 0.0 and 1.0)
    /// * `block_targets` - Block confirmation targets, in any order (must be positive, at
    ///   most [`MAX_BLOCK_TARGET`](Self::MAX_BLOCK_TARGET), and differ in their whole number)
    /// * `short_term_window` - Duration for short-term inflow analysis
    /// * `long_term_window` - Duration for long-term inflow analysis
    pub fn with_config(
        probabilities: Vec<f64>,
        mut block_targets: Vec<f64>,
        short_term_window: Duration,
        long_term_window: Duration,
    ) -> Result<Self> {
        // The range checks also refuse NaN and infinite values.
        if probabilities.is_empty() {
            return Err(AugurError::invalid_config(
                "At least one probability level must be provided",
            ));
        }
        if block_targets.is_empty() {
            return Err(AugurError::invalid_config(
                "At least one block target must be provided",
            ));
        }
        if !probabilities.iter().all(|p| (0.0..=1.0).contains(p)) {
            return Err(AugurError::invalid_config(
                "All probabilities must be between 0.0 and 1.0",
            ));
        }
        if !block_targets
            .iter()
            .all(|&t| t > 0.0 && t <= Self::MAX_BLOCK_TARGET)
        {
            return Err(AugurError::invalid_config(format!(
                "All block targets must be positive and at most {max}",
                max = Self::MAX_BLOCK_TARGET
            )));
        }
        block_targets.sort_by(f64::total_cmp);
        // Estimates have whole numbers as keys, so one would silently replace the other.
        if block_targets
            .windows(2)
            .any(|t| t[0].trunc() == t[1].trunc())
        {
            return Err(AugurError::invalid_config(
                "No two block targets may have the same whole number of blocks",
            ));
        }

        Ok(Self {
            calculator: FeeCalculator::new(&probabilities, block_targets),
            probabilities,
            short_term_window,
            long_term_window,
            ..Self::default()
        })
    }

    /// Sets the fee floor in sat/vB, [`DEFAULT_MIN_FEE_RATE`](Self::DEFAULT_MIN_FEE_RATE)
    /// unless set.
    ///
    /// Transactions below the floor are ignored and no lower fee rate is quoted. Use the relay
    /// minimum of the node the snapshots come from, 0.1 for Bitcoin Core 29.1 or later.
    pub fn with_min_fee_rate(mut self, min_fee_rate: f64) -> Result<Self> {
        let bucket_min = (min_fee_rate.ln() * 100.0).ceil();
        if !(bucket_min.is_finite() && bucket_min <= f64::from(BUCKET_MAX)) {
            return Err(AugurError::invalid_config(format!(
                "The minimum fee rate must be above 0 and at most 22026 sat/vB, was {min_fee_rate}"
            )));
        }
        self.bucket_min = bucket_min as i32;
        Ok(self)
    }

    /// Calculates fee estimates based on historical mempool snapshots.
    ///
    /// This method analyzes the provided mempool snapshots to generate fee estimates
    /// for each block target and confidence level.
    ///
    /// # Arguments
    /// * `snapshots` - A slice of historical mempool snapshots, ideally covering
    ///   at least the past 24 hours.
    /// * `num_blocks` - Optional specific block target to estimate for, from
    ///   [`MIN_NUM_BLOCKS`](Self::MIN_NUM_BLOCKS) (we can't simulate partial blocks) to
    ///   [`MAX_BLOCK_TARGET`](Self::MAX_BLOCK_TARGET).
    ///
    /// # Returns
    /// A `FeeEstimate` object containing the calculated estimates, or an error if `num_blocks`
    /// is out of range. Targets and confidence levels without a trustworthy fee rate are left
    /// out. That is all of them until two snapshots of the same block height, at least a second
    /// apart, fall within the short-term window.
    pub fn calculate_estimates(
        &self,
        snapshots: &[MempoolSnapshot],
        num_blocks: Option<f64>,
    ) -> Result<FeeEstimate> {
        self.estimate_prepared(&self.prepare(snapshots), num_blocks)
    }

    /// Does the part of [`calculate_estimates`](Self::calculate_estimates) that is the same for
    /// every block target, and takes nearly all of its time.
    pub fn prepare(&self, snapshots: &[MempoolSnapshot]) -> PreparedHistory {
        let mut snapshots: Vec<&MempoolSnapshot> = snapshots.iter().collect();
        snapshots.sort_by_key(|snapshot| snapshot.timestamp);
        let inflows = |window| calculate_inflows(&snapshots, window, self.bucket_min);
        PreparedHistory(snapshots.last().map(|latest| Prepared {
            timestamp: latest.timestamp,
            mempool: dense_buckets(latest, self.bucket_min),
            short_inflows: inflows(self.short_term_window),
            long_inflows: inflows(self.long_term_window),
        }))
    }

    /// Like [`calculate_estimates`](Self::calculate_estimates), from a history that this same
    /// estimator has prepared.
    pub fn estimate_prepared(
        &self,
        history: &PreparedHistory,
        num_blocks: Option<f64>,
    ) -> Result<FeeEstimate> {
        let custom_calculator = match num_blocks {
            None => None,
            Some(blocks) if (Self::MIN_NUM_BLOCKS..=Self::MAX_BLOCK_TARGET).contains(&blocks) => {
                Some(FeeCalculator::new(&self.probabilities, vec![blocks]))
            }
            Some(blocks) => {
                return Err(AugurError::invalid_parameter(format!(
                    "num_blocks must be at least {min} and at most {max}, was {blocks}",
                    min = Self::MIN_NUM_BLOCKS,
                    max = Self::MAX_BLOCK_TARGET
                )));
            }
        };
        let calculator = custom_calculator.as_ref().unwrap_or(&self.calculator);

        let Some(history) = &history.0 else {
            return Ok(FeeEstimate::empty(Timestamp::now()));
        };
        let fee_rates = calculator.get_fee_estimates(
            &history.mempool,
            history.short_inflows.as_ref(),
            history.long_inflows.as_ref(),
        );

        let mut estimates = BTreeMap::new();
        for (&target, fee_rates) in calculator.block_targets().iter().zip(fee_rates.rows()) {
            let probabilities: BTreeMap<_, _> = self
                .probabilities
                .iter()
                .zip(fee_rates)
                .filter_map(|(&p, fee_rate)| fee_rate.map(|fee_rate| (OrderedFloat(p), fee_rate)))
                .collect();
            if !probabilities.is_empty() {
                let blocks = target as u32;
                estimates.insert(blocks, BlockTarget::new(blocks, probabilities));
            }
        }
        Ok(FeeEstimate::new(estimates, history.timestamp))
    }
}

impl Default for FeeEstimator {
    fn default() -> Self {
        Self {
            probabilities: Self::DEFAULT_PROBABILITIES.to_vec(),
            short_term_window: Self::DEFAULT_SHORT_TERM_WINDOW,
            long_term_window: Self::DEFAULT_LONG_TERM_WINDOW,
            bucket_min: 0,
            calculator: FeeCalculator::new(
                Self::DEFAULT_PROBABILITIES,
                Self::DEFAULT_BLOCK_TARGETS.to_vec(),
            ),
        }
    }
}
