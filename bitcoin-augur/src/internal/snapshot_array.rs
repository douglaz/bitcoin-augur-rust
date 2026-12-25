use chrono::{DateTime, Utc};
use ndarray::Array1;

use crate::internal::BUCKET_MAX;
use crate::mempool_snapshot::MempoolSnapshot;

/// A snapshot with one weight per bucket, from [`BUCKET_MAX`] down to the fee floor, so that
/// the best-paying transactions come first.
pub(crate) struct SnapshotArray {
    pub timestamp: DateTime<Utc>,
    pub block_height: u32,
    pub buckets: Array1<f64>,
}

impl SnapshotArray {
    /// Buckets above the ceiling count towards the highest one, so their block space is not
    /// forgotten. Buckets below `bucket_min` are dropped.
    pub fn from_snapshot(snapshot: &MempoolSnapshot, bucket_min: i32) -> Self {
        let mut buckets = Array1::zeros((BUCKET_MAX - bucket_min + 1) as usize);
        for (&bucket, &weight) in snapshot.bucketed_weights.range(bucket_min..) {
            buckets[(BUCKET_MAX - bucket.min(BUCKET_MAX)) as usize] += weight as f64;
        }
        Self {
            timestamp: snapshot.timestamp,
            block_height: snapshot.block_height,
            buckets,
        }
    }
}
