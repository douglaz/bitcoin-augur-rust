use chrono::Duration;
use ndarray::{Array1, Zip};
use std::collections::BTreeMap;

use crate::internal::SnapshotArray;

/// Calculates how much weight enters each bucket in 10 minutes.
///
/// Compares the first and the last snapshot of every block height, so that mined transactions
/// don't hide new ones. `snapshots` must be in time order.
///
/// Returns `None` when no block height was observed for at least a second in total: nothing is
/// known about the inflow then, which is not the same as no inflow.
pub(crate) fn calculate_inflows(
    snapshots: &[SnapshotArray],
    timeframe: Duration,
) -> Option<Array1<f64>> {
    let latest = snapshots.last()?;

    let mut blocks: BTreeMap<u32, (&SnapshotArray, &SnapshotArray)> = BTreeMap::new();
    for snapshot in snapshots {
        if latest.timestamp - snapshot.timestamp <= timeframe {
            blocks
                .entry(snapshot.block_height)
                .and_modify(|(_, last)| *last = snapshot)
                .or_insert((snapshot, snapshot));
        }
    }

    let mut inflows = Array1::zeros(latest.buckets.len());
    let mut observed = Duration::zero();
    for (first, last) in blocks.into_values() {
        observed += last.timestamp - first.timestamp;
        Zip::from(&mut inflows)
            .and(&first.buckets)
            .and(&last.buckets)
            .for_each(|inflow, before, after| *inflow += (after - before).max(0.0));
    }

    let seconds = observed.num_seconds();
    (seconds > 0).then(|| inflows * (600.0 / seconds as f64))
}
