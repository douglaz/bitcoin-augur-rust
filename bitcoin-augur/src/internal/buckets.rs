use ndarray::Array1;

use crate::internal::BUCKET_MAX;
use crate::mempool_snapshot::MempoolSnapshot;

/// The weight per bucket of a snapshot, from [`BUCKET_MAX`] down to the fee floor, so that the
/// best-paying transactions come first.
///
/// Buckets above the ceiling count towards the highest one, so their block space is not
/// forgotten. Buckets below `bucket_min` are dropped.
pub(crate) fn dense_buckets(snapshot: &MempoolSnapshot, bucket_min: i32) -> Array1<f64> {
    let mut buckets = Array1::zeros((BUCKET_MAX - bucket_min + 1) as usize);
    for (&bucket, &weight) in snapshot.bucketed_weights.range(bucket_min..) {
        buckets[(BUCKET_MAX - bucket.min(BUCKET_MAX)) as usize] += weight as f64;
    }
    buckets
}
