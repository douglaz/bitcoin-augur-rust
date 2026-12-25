use jiff::SignedDuration;
use ndarray::{Array1, Zip};
use std::collections::BTreeMap;
use std::time::Duration;

use crate::internal::{dense_buckets, BUCKET_MAX};
use crate::mempool_snapshot::MempoolSnapshot;

/// Calculates how much weight enters each bucket in 10 minutes.
///
/// Compares the first and the last snapshot of every block height, so that mined transactions
/// don't hide new ones. `snapshots` must be in time order. Only those that are compared are
/// expanded, because a whole day of them takes tens of megabytes.
///
/// Returns `None` when no block height was observed for at least a second in total: nothing is
/// known about the inflow then, which is not the same as no inflow.
pub(crate) fn calculate_inflows(
    snapshots: &[&MempoolSnapshot],
    timeframe: Duration,
    bucket_min: i32,
) -> Option<Array1<f64>> {
    let latest = snapshots.last()?;

    let mut blocks: BTreeMap<u32, (&MempoolSnapshot, &MempoolSnapshot)> = BTreeMap::new();
    for &snapshot in snapshots {
        if latest
            .timestamp
            .duration_since(snapshot.timestamp)
            .unsigned_abs()
            <= timeframe
        {
            blocks
                .entry(snapshot.block_height)
                .and_modify(|(_, last)| *last = snapshot)
                .or_insert((snapshot, snapshot));
        }
    }

    let mut inflows = Array1::zeros((BUCKET_MAX - bucket_min + 1) as usize);
    let mut observed = SignedDuration::ZERO;
    for (first, last) in blocks.into_values() {
        observed += last.timestamp.duration_since(first.timestamp);
        Zip::from(&mut inflows)
            .and(&dense_buckets(first, bucket_min))
            .and(&dense_buckets(last, bucket_min))
            .for_each(|inflow, before, after| *inflow += (after - before).max(0.0));
    }

    let seconds = observed.as_secs();
    (seconds > 0).then(|| inflows * (600.0 / seconds as f64))
}
