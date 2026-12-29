use bitcoin_augur::{AugurError, FeeEstimate, FeeEstimator, MempoolSnapshot, PreparedHistory};
use jiff::Timestamp;
use std::sync::Arc;
use thiserror::Error;
use tokio::sync::{RwLock, Semaphore};
use tokio::task::{spawn_blocking, JoinError};
use tokio::time::{interval, Duration, Instant, MissedTickBehavior};
use tracing::{error, info};

use crate::bitcoin::{BitcoinClient, RpcError};
use crate::persistence::{compact, PersistenceError, SnapshotStore};

/// The estimator looks at the last 24 hours.
const HISTORY: Duration = FeeEstimator::DEFAULT_LONG_TERM_WINDOW;

/// Historical estimates at the same time. Each reads some hundred snapshots from the disk.
const MAX_HISTORY_READS: usize = 2;

/// Mempool collector errors. Their text is for the log only: it may hold addresses and paths.
#[derive(Error, Debug)]
pub enum CollectorError {
    #[error(transparent)]
    RpcError(#[from] RpcError),

    #[error(transparent)]
    PersistenceError(#[from] PersistenceError),

    #[error(transparent)]
    EstimationError(#[from] AugurError),

    /// Fees from the snapshots of two networks would look right and be wrong.
    #[error(
        "The node is on the network {node}, but the data folder belongs to {folder}. \
         Use another folder for this node (--data-dir)"
    )]
    OtherNetwork { node: String, folder: String },

    #[error("No fee estimates available yet")]
    NoFees,

    #[error("Too many calculations at once")]
    Busy,

    #[error("Background task failed")]
    Task(#[from] JoinError),
}

/// The newest fees
struct Fees {
    estimate: FeeEstimate,
    /// For the fees of a single target
    prepared: PreparedHistory,
    /// What the node accepts at least, in sat/vB
    min_fee_rate: f64,
}

/// What the latest collections led to
#[derive(Default)]
struct Status {
    fees: Option<Fees>,
    last_success: Option<Instant>,
    /// Why the last collection failed, without anything private
    failure: Option<&'static str>,
}

/// Service that periodically collects mempool data and calculates fee estimates
pub struct MempoolCollector {
    bitcoin_client: BitcoinClient,
    snapshot_store: SnapshotStore,
    fee_estimator: FeeEstimator,
    interval: Duration,
    /// The snapshots of the last 24 hours, oldest first. Only used on blocking threads.
    history: RwLock<Vec<MempoolSnapshot>>,
    status: RwLock<Status>,
    history_reads: Arc<Semaphore>,
}

impl MempoolCollector {
    /// Creates a new mempool collector that collects once per `interval`
    pub fn new(
        bitcoin_client: BitcoinClient,
        snapshot_store: SnapshotStore,
        fee_estimator: FeeEstimator,
        interval: Duration,
    ) -> Self {
        Self {
            bitcoin_client,
            snapshot_store,
            fee_estimator,
            interval,
            history: RwLock::default(),
            status: RwLock::default(),
            history_reads: Arc::new(Semaphore::new(MAX_HISTORY_READS)),
        }
    }

    /// Collects forever, whatever fails
    pub async fn run(self: Arc<Self>) {
        let mut interval = interval(self.interval);
        interval.set_missed_tick_behavior(MissedTickBehavior::Delay);
        loop {
            interval.tick().await;
            self.collect().await;
        }
    }

    /// Fetches the mempool and updates the fee estimates. A failure is logged and remembered.
    pub async fn collect(self: &Arc<Self>) {
        let Err(e) = self.try_collect().await else {
            return;
        };
        let failure = match &e {
            CollectorError::RpcError(e) => e.public_reason(),
            CollectorError::OtherNetwork { .. } => {
                "the Bitcoin node is on another network than the stored snapshots"
            }
            CollectorError::PersistenceError(_) => "the data folder can't be read",
            _ => "internal error",
        };
        // The alternate format also shows causes, such as a refused connection.
        error!(
            "Mempool collection failed: {e:#}",
            e = anyhow::Error::from(e)
        );
        self.status.write().await.failure = Some(failure);
    }

    async fn try_collect(self: &Arc<Self>) -> Result<(), CollectorError> {
        let mempool = self.bitcoin_client.get_mempool().await?;
        let this = self.clone();
        spawn_blocking(move || {
            let folder = this.snapshot_store.chain(&mempool.chain)?;
            if folder != mempool.chain {
                return Err(CollectorError::OtherNetwork {
                    node: mempool.chain,
                    folder: folder.to_string(),
                });
            }
            let snapshot = MempoolSnapshot::from_transactions(
                mempool.transactions,
                mempool.height,
                // The clock may have been set back meanwhile.
                mempool.time.min(Timestamp::now()),
            );
            this.record(snapshot, mempool.min_fee_rate)
        })
        .await?
    }

    /// Adds a new snapshot to the history and calculates the fee estimates from it.
    fn record(&self, snapshot: MempoolSnapshot, min_fee_rate: f64) -> Result<(), CollectorError> {
        // Fees come from memory, so they are right even when the disk is full.
        if let Err(e) = self.snapshot_store.save_snapshot(&snapshot) {
            error!("Failed to save a snapshot. It will be missing after a restart: {e}");
        }

        let mut history = self.history.blocking_write();
        // Later ones exist when the clock was set back. They would count as the newest.
        let times = snapshot.timestamp - HISTORY..snapshot.timestamp;
        history.retain(|old| times.contains(&old.timestamp));
        history.push(compact(snapshot));

        let prepared = self.fee_estimator.prepare(&history);
        let estimate = self.fee_estimator.estimate_prepared(&prepared, None)?;
        info!(
            "Calculated fee estimates for {targets} block targets from {snapshots} snapshots",
            targets = estimate.estimates.len(),
            snapshots = history.len()
        );
        *self.status.blocking_write() = Status {
            fees: Some(Fees {
                estimate,
                prepared,
                min_fee_rate,
            }),
            last_success: Some(Instant::now()),
            failure: None,
        };
        Ok(())
    }

    /// Reads the snapshots of the last 24 hours from the disk. With `estimate`, the fees from
    /// them are served until the first collection.
    pub async fn load_history(self: &Arc<Self>, estimate: bool) -> Result<(), CollectorError> {
        let this = self.clone();
        spawn_blocking(move || {
            let now = Timestamp::now();
            let snapshots = this.snapshot_store.get_snapshots(now - HISTORY, now)?;
            info!("Loaded {count} snapshots", count = snapshots.len());
            let fees = if estimate && !snapshots.is_empty() {
                let prepared = this.fee_estimator.prepare(&snapshots);
                Some(Fees {
                    estimate: this.fee_estimator.estimate_prepared(&prepared, None)?,
                    prepared,
                    min_fee_rate: 0.0,
                })
            } else {
                None
            };
            // In the order of `record`, so that neither waits for the other.
            let mut history = this.history.blocking_write();
            let mut status = this.status.blocking_write();
            // A collection has newer ones.
            if status.last_success.is_none() {
                *history = snapshots;
                status.fees = fees;
            }
            Ok(())
        })
        .await?
    }

    /// Why the fees can't be trusted now, or `None` if they can: a collection must have succeeded
    /// within three intervals, and never less than 90 seconds. Holds nothing private.
    pub async fn problem(&self) -> Option<String> {
        self.problem_in(&*self.status.read().await)
    }

    /// The age from which on fees can't be trusted
    fn max_age(&self) -> Duration {
        self.interval.saturating_mul(3).max(Duration::from_secs(90))
    }

    fn problem_in(&self, status: &Status) -> Option<String> {
        let limit = self.max_age();
        let problem = match status.last_success.map(|time| time.elapsed()) {
            Some(age) if age < limit => return None,
            Some(age) => format!(
                "The last successful mempool collection was {seconds} seconds ago",
                seconds = age.as_secs()
            ),
            None => "No mempool collection has succeeded yet".to_string(),
        };
        Some(match status.failure {
            Some(failure) => format!("{problem}: {failure}"),
            None => problem,
        })
    }

    /// The network of all fees, or `None` while it is not known
    pub fn network(&self) -> Option<&str> {
        self.snapshot_store.known_chain()
    }

    /// Gets the latest fee estimate, and whether it is too old to trust
    pub async fn get_latest_estimate(&self) -> Option<(FeeEstimate, bool)> {
        let status = self.status.read().await;
        let stale = self.problem_in(&status).is_some();
        let fees = status.fees.as_ref()?;
        Some((at_least(fees.min_fee_rate, fees.estimate.clone()), stale))
    }

    /// Calculates fee estimates for a specific block target, and whether they are too old to trust
    pub async fn get_estimate_for_blocks(
        &self,
        num_blocks: f64,
    ) -> Result<(FeeEstimate, bool), CollectorError> {
        let status = self.status.read().await;
        let fees = status.fees.as_ref().ok_or(CollectorError::NoFees)?;
        let estimate = self
            .fee_estimator
            .estimate_prepared(&fees.prepared, Some(num_blocks))?;
        let estimate = at_least(fees.min_fee_rate, estimate);
        Ok((estimate, self.problem_in(&status).is_some()))
    }

    /// Gets the fee estimate for a time in the past, from the 24 hours before it, and whether it was
    /// too old to trust at that time. Refuses beyond the limit. The work counts until it ends, even
    /// if the client is gone.
    pub async fn get_estimate_for_time(
        self: &Arc<Self>,
        time: Timestamp,
    ) -> Result<(FeeEstimate, bool), CollectorError> {
        let permit = self.history_reads.clone().try_acquire_owned();
        let permit = permit.map_err(|_| CollectorError::Busy)?;
        let this = self.clone();
        spawn_blocking(move || {
            let _permit = permit;
            let windows = [FeeEstimator::DEFAULT_SHORT_TERM_WINDOW, HISTORY];
            let snapshots =
                this.snapshot_store
                    .get_compared_snapshots(time - HISTORY, time, windows)?;
            let estimate = this.fee_estimator.calculate_estimates(&snapshots, None)?;
            let age = time.duration_since(estimate.timestamp).unsigned_abs();
            Ok((estimate, age >= this.max_age()))
        })
        .await?
    }

    /// Deletes snapshots older than `days_to_keep` once a day
    pub async fn run_cleanup(self: Arc<Self>, days_to_keep: i64) {
        let mut interval = interval(Duration::from_secs(24 * 60 * 60));
        loop {
            interval.tick().await;
            let this = self.clone();
            let cleanup = move || this.snapshot_store.cleanup_old_snapshots(days_to_keep);
            let deleted = spawn_blocking(cleanup).await.map_err(CollectorError::from);
            match deleted.and_then(|deleted| Ok(deleted?)) {
                Ok(deleted) => info!("Deleted {deleted} old snapshot directories"),
                Err(e) => error!("Cleanup failed: {e}"),
            }
        }
    }
}

/// Raises the fee rates that the node would not accept.
fn at_least(min_fee_rate: f64, mut estimate: FeeEstimate) -> FeeEstimate {
    for target in estimate.estimates.values_mut() {
        for fee_rate in target.probabilities.values_mut() {
            *fee_rate = fee_rate.max(min_fee_rate);
        }
    }
    estimate
}

#[cfg(test)]
mod tests {
    use super::*;
    use jiff::SignedDuration;
    use tempfile::TempDir;

    fn collector() -> (Arc<MempoolCollector>, TempDir) {
        let dir = TempDir::new().unwrap();
        let collector = MempoolCollector::new(
            BitcoinClient::Mock,
            SnapshotStore::new(dir.path()).unwrap(),
            FeeEstimator::new(),
            Duration::from_secs(30),
        );
        (Arc::new(collector), dir)
    }

    #[tokio::test]
    async fn past_fees_beyond_the_limit_are_refused() {
        let (collector, _dir) = collector();
        let past = || collector.get_estimate_for_time(Timestamp::now());
        let limit = collector.history_reads.clone();
        let taken = limit.try_acquire_many_owned(MAX_HISTORY_READS as u32);
        assert!(matches!(past().await, Err(CollectorError::Busy)));
        // Nothing else is ever refused.
        collector.collect().await;
        assert_eq!(collector.problem().await, None);
        assert!(collector.get_estimate_for_blocks(6.0).await.is_ok());
        drop(taken);
        assert!(past().await.is_ok());
    }

    #[test]
    fn the_history_is_the_day_before_the_newest_snapshot() {
        let (collector, _dir) = collector();
        let now = Timestamp::now();
        // The last step is a clock that is set back.
        for (hours, expected) in [(-26, 1), (-20, 2), (-1, 2), (1, 3), (0, 3)] {
            let time = now + SignedDuration::from_hours(hours);
            let snapshot = MempoolSnapshot::empty(1, time);
            collector.record(snapshot, 0.0).unwrap();
            let history = collector.history.blocking_read();
            assert_eq!(history.len(), expected, "{hours}");
            assert_eq!(history.last().unwrap().timestamp, time);
        }
    }

    #[tokio::test]
    async fn no_fee_is_below_what_the_node_accepts() {
        let (collector, _dir) = collector();
        let now = Timestamp::now();
        for (seconds, min_fee_rate, expected) in
            [(60, 5.0, None), (30, 5.0, Some(5.0)), (0, 0.1, Some(1.0))]
        {
            let snapshot = MempoolSnapshot::empty(1, now - SignedDuration::from_secs(seconds));
            let this = collector.clone();
            let record = spawn_blocking(move || this.record(snapshot, min_fee_rate));
            record.await.unwrap().unwrap();
            let (all, _) = collector.get_latest_estimate().await.unwrap();
            let (single, _) = collector.get_estimate_for_blocks(6.0).await.unwrap();
            assert_eq!(all.get_fee_rate(6, 0.95), expected);
            assert_eq!(single.get_fee_rate(6, 0.95), expected);
        }
    }

    #[tokio::test]
    async fn stored_fees_are_only_served_when_asked_for_and_there() {
        for (stored, asked) in [(false, true), (true, false), (true, true)] {
            let (collector, _dir) = collector();
            if stored {
                let snapshot = MempoolSnapshot::empty(1, Timestamp::now());
                collector.snapshot_store.save_snapshot(&snapshot).unwrap();
            }
            collector.load_history(asked).await.unwrap();
            let estimate = collector.get_latest_estimate().await;
            assert_eq!(estimate.is_some(), stored && asked, "{stored} {asked}");
            let single = collector.get_estimate_for_blocks(6.0).await;
            assert_eq!(single.is_ok(), stored && asked, "{stored} {asked}");
        }
    }

    #[tokio::test(start_paused = true)]
    async fn fees_are_too_old_after_exactly_three_intervals() {
        let (collector, _dir) = collector();
        collector.collect().await;
        tokio::time::advance(Duration::from_millis(89_999)).await;
        assert_eq!(collector.problem().await, None);
        tokio::time::advance(Duration::from_millis(1)).await;
        assert!(collector.problem().await.is_some());
    }

    #[tokio::test(start_paused = true)]
    async fn old_snapshots_are_deleted_once_a_day() {
        let (collector, _dir) = collector();
        let time = Timestamp::now() - HISTORY * 40;
        let store = &collector.snapshot_store;
        let save = || store.save_snapshot(&MempoolSnapshot::empty(1, time));
        let left = || store.get_snapshots(time, time).unwrap().len();
        save().unwrap();
        tokio::spawn(collector.clone().run_cleanup(30));
        tokio::time::sleep(Duration::from_secs(1)).await;
        assert_eq!(left(), 0);
        save().unwrap();
        tokio::time::sleep(Duration::from_secs(23 * 60 * 60)).await;
        assert_eq!(left(), 1);
        tokio::time::sleep(Duration::from_secs(60 * 60)).await;
        assert_eq!(left(), 0);
    }
}
