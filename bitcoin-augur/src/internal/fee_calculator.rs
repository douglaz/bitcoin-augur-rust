use ndarray::{Array1, Array2};
use statrs::function::gamma::gamma_ur;

use crate::internal::BUCKET_MAX;

/// Weight units in a block.
const BLOCK_WEIGHT: f64 = 4_000_000.0;

/// Highest fee rate that is quoted, in sat/vB: the top bucket, rounded up.
const MAX_FEE_RATE: f64 = 22_027.0;

/// Finds the lowest fee rate that would confirm in time.
pub(crate) struct FeeCalculator {
    block_targets: Vec<f64>,
    /// Blocks to expect for each block target (row) and probability (column).
    expected_blocks: Array2<usize>,
}

impl FeeCalculator {
    /// `block_targets` must be in ascending order, positive and finite.
    pub fn new(probabilities: &[f64], block_targets: Vec<f64>) -> Self {
        let shape = (block_targets.len(), probabilities.len());
        let expected_blocks = Array2::from_shape_fn(shape, |(i, j)| {
            expected_blocks(block_targets[i], probabilities[j])
        });
        Self {
            block_targets,
            expected_blocks,
        }
    }

    pub fn block_targets(&self) -> &[f64] {
        &self.block_targets
    }

    /// Calculates the fee rate in sat/vB for each block target (row) and probability (column).
    ///
    /// All arrays run from the highest bucket down to the fee floor. An inflow is `None` when
    /// there was too little history to measure it.
    ///
    /// A fee rate is `None` when the short-term inflow is unknown, when no block is expected in
    /// time, or when even the highest bucket would not be mined at the short-term inflow and no
    /// shorter target has a fee rate.
    pub fn get_fee_estimates(
        &self,
        mempool: &Array1<f64>,
        short_inflows: Option<&Array1<f64>>,
        long_inflows: Option<&Array1<f64>>,
    ) -> Array2<Option<f64>> {
        let mut fee_rates = Array2::from_elem(self.expected_blocks.dim(), None);
        let Some(short_inflows) = short_inflows else {
            return fee_rates;
        };

        // Half of the short-term inflow is a buffer for what arrives before the next block.
        let mempool = mempool + &(short_inflows / 2.0);

        // A longer target never costs more than a shorter one.
        let mut lowest = vec![f64::INFINITY; self.expected_blocks.ncols()];

        for ((i, j), &blocks) in self.expected_blocks.indexed_iter() {
            if blocks == 0 {
                continue;
            }
            let target = self.block_targets[i];
            let short = lowest_mined(&mempool, short_inflows, blocks, target);
            // Block's version still averages "nothing" with the long-term bucket and quotes.
            if short != NOTHING_MINED {
                let long = long_inflows.map_or(NOTHING_MINED, |inflows| {
                    lowest_mined(&mempool, inflows, blocks, target)
                });

                // The long-term inflow counts more for longer targets, and alone at 144 blocks.
                let weight = 1.0 - (1.0 - target / 144.0).powi(2);
                let bucket = f64::from(short) * (1.0 - weight) + f64::from(long) * weight;
                lowest[j] = lowest[j].min((bucket / 100.0).exp());
            }
            if lowest[j] <= MAX_FEE_RATE {
                fee_rates[[i, j]] = Some(lowest[j]);
            }
        }
        fee_rates
    }
}

/// The bucket that stands for "no fee rate is high enough".
const NOTHING_MINED: i32 = BUCKET_MAX + 1;

/// The lowest bucket that is mined completely when `blocks` blocks arrive in the time `target`
/// blocks usually take.
///
/// Mining block by block gives the same bucket as this single pass, `simulation_is_comparison`
/// in `formal/Augur/Theorems.lean`: a bucket is mined when everything that waits or arrives in
/// it and above it fits in the blocks.
fn lowest_mined(mempool: &Array1<f64>, inflows: &Array1<f64>, blocks: usize, target: f64) -> i32 {
    let mut space = BLOCK_WEIGHT * blocks as f64;
    let mined_buckets = mempool
        .iter()
        .zip(inflows)
        .take_while(|(waiting, inflow)| {
            space -= *waiting + *inflow * target.trunc();
            space >= 0.0
        })
        .count();
    NOTHING_MINED - mined_buckets as i32
}

/// The largest number of blocks that is found with at least `probability` in the time `target`
/// blocks usually take.
fn expected_blocks(target: f64, probability: f64) -> usize {
    // Block arrivals follow a Poisson distribution, so P(X < k) is this gamma function.
    (1..(target * 4.0) as usize)
        .rev()
        .find(|&k| 1.0 - gamma_ur(k as f64, target) >= probability)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn weight_that_exactly_fills_the_blocks_is_mined() {
        // 7 blocks of time bring 7,000,000, and 3 blocks hold 12,000,000. Mining block by block
        // adds a third of that three times, where rounding can leave a rest.
        let inflows = Array1::from(vec![1_000_000.0]);
        for (waiting, bucket) in [(5_000_000.0, BUCKET_MAX), (5_000_001.0, NOTHING_MINED)] {
            let mempool = Array1::from(vec![waiting]);
            assert_eq!(lowest_mined(&mempool, &inflows, 3, 7.9), bucket);
        }
    }
}
