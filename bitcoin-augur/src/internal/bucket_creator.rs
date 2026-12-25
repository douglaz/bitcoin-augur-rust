use crate::mempool_transaction::MempoolTransaction;
use std::collections::BTreeMap;

/// Highest fee rate bucket, e^10 = 22,026 sat/vB. Higher fee rates are counted in it.
pub(crate) const BUCKET_MAX: i32 = 1000;

/// Sums transaction weights per fee rate bucket, `round(ln(fee rate) * 100)`.
///
/// Fee rates below 1 sat/vB get negative buckets. The estimator drops the ones below its
/// fee floor. Transactions without a fee have no bucket.
pub(crate) fn create_fee_rate_buckets(transactions: &[MempoolTransaction]) -> BTreeMap<i32, u64> {
    let mut buckets = BTreeMap::new();
    for transaction in transactions {
        let fee_rate = transaction.fee_rate();
        if fee_rate > 0.0 {
            // Kotlin's `round` takes ties to the even neighbour.
            let bucket = (fee_rate.ln() * 100.0).round_ties_even() as i32;
            let weight: &mut u64 = buckets.entry(bucket.min(BUCKET_MAX)).or_default();
            *weight = weight.saturating_add(transaction.weight);
        }
    }
    buckets
}
