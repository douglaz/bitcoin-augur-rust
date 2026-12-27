use bitcoin_augur::MempoolSnapshot;
use jiff::{civil::Date, tz::Offset, Span, Timestamp, ToSpan};
use std::fs::{self, File};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use thiserror::Error;
use tracing::{debug, info, warn};

/// The networks of Bitcoin Core, and the invented one of test mode
const CHAINS: [&str; 6] = ["main", "test", "testnet4", "signet", "regtest", "test mode"];

/// Persistence layer errors
#[derive(Error, Debug)]
pub enum PersistenceError {
    #[error("IO error: {0}")]
    IoError(#[from] std::io::Error),

    #[error("JSON serialization error: {0}")]
    JsonError(#[from] serde_json::Error),
}

/// Manages persistent storage of mempool snapshots
pub struct SnapshotStore {
    data_dir: PathBuf,
    /// The network of the snapshots, once it is known
    chain: OnceLock<String>,
}

impl SnapshotStore {
    /// Creates a new snapshot store with the specified data directory
    pub fn new(data_dir: impl AsRef<Path>) -> Result<Self, PersistenceError> {
        let data_dir = data_dir.as_ref().to_path_buf();

        // Ensure the data directory exists
        fs::create_dir_all(&data_dir)?;

        info!(
            "Initialized snapshot store at: {path}",
            path = data_dir.display()
        );

        // Without a file that names a network, `chain` decides at the first collection.
        let stored = fs::read_to_string(data_dir.join("chain")).unwrap_or_default();
        let chain = match stored.trim() {
            known if CHAINS.contains(&known) => known.to_string().into(),
            _ => OnceLock::new(),
        };
        Ok(Self { data_dir, chain })
    }

    /// The network of the stored snapshots, unless it is not known yet. Anyone may see it, so it is
    /// never other text from a damaged file.
    pub fn known_chain(&self) -> Option<&str> {
        let chain = self.chain.get()?.as_str();
        CHAINS.contains(&chain).then_some(chain)
    }

    /// The network that the data folder belongs to, from its file `chain`. A folder without that file
    /// is given to `current`.
    pub fn chain(&self, current: &str) -> Result<&str, PersistenceError> {
        let path = self.data_dir.join("chain");
        let chain = match self.chain.get() {
            Some(chain) => chain,
            None => {
                let stored = match fs::read_to_string(&path) {
                    Ok(chain) => chain.trim().to_string(),
                    Err(e)
                        if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) =>
                    {
                        current.to_string()
                    }
                    Err(e) => return Err(e.into()),
                };
                self.chain.get_or_init(|| stored)
            }
        };
        if !path.exists() {
            // Fees don't need the disk, so a full one doesn't stop them. The next collection tries again.
            if let Err(e) = write_whole(&path, chain) {
                warn!("Failed to note the network of the snapshots: {e}");
            }
        }
        Ok(chain)
    }

    /// Saves a mempool snapshot to disk, as `YYYY-MM-DD/HEIGHT_UNIXTIME.json` by UTC date
    pub fn save_snapshot(&self, snapshot: &MempoolSnapshot) -> Result<(), PersistenceError> {
        let date_dir = self.date_dir(snapshot.timestamp);
        fs::create_dir_all(&date_dir)?;

        let file_path = date_dir.join(format!(
            "{height}_{timestamp}.json",
            height = snapshot.block_height,
            timestamp = snapshot.timestamp.as_second()
        ));

        write_whole(&file_path, &serde_json::to_string_pretty(snapshot)?)?;

        debug!("Saved snapshot to: {path}", path = file_path.display());

        Ok(())
    }

    /// Retrieves snapshots within a time range, oldest first. Files that can't be read are
    /// logged and left out.
    pub fn get_snapshots(
        &self,
        start: Timestamp,
        end: Timestamp,
    ) -> Result<Vec<MempoolSnapshot>, PersistenceError> {
        let mut snapshots = Vec::new();

        let last_date = utc_date(end);
        for date in utc_date(start)
            .series(1.day())
            .take_while(|date| *date <= last_date)
        {
            let date_dir = self.data_dir.join(date.to_string());
            if !date_dir.is_dir() {
                continue;
            }
            let entries = match fs::read_dir(&date_dir) {
                Ok(entries) => entries,
                Err(e) => {
                    warn!("Skipping the snapshots of {date}: {e}");
                    continue;
                }
            };
            for entry in entries {
                let path = entry?.path();
                let in_range = path
                    .extension()
                    .is_some_and(|extension| extension == "json")
                    && Self::extract_timestamp_from_filename(&path)
                        .is_some_and(|t| (start.as_second()..=end.as_second()).contains(&t));
                if in_range {
                    match Self::read_snapshot(&path) {
                        Ok(snapshot) => snapshots.push(snapshot),
                        Err(e) => {
                            warn!("Skipping snapshot {path}: {e}", path = path.display());
                        }
                    }
                }
            }
        }

        snapshots.sort_by_key(|s| s.timestamp);

        debug!(
            "Retrieved {count} snapshots from {start} to {end}",
            count = snapshots.len()
        );

        Ok(snapshots)
    }

    fn date_dir(&self, time: Timestamp) -> PathBuf {
        self.data_dir.join(utc_date(time).to_string())
    }

    fn read_snapshot(path: &Path) -> Result<MempoolSnapshot, PersistenceError> {
        Ok(compact(serde_json::from_slice(&fs::read(path)?)?))
    }

    /// Cleans up old snapshots older than the specified number of days
    pub fn cleanup_old_snapshots(&self, days_to_keep: i64) -> Result<usize, PersistenceError> {
        let Some(cutoff_date) = Span::new()
            .try_days(days_to_keep)
            .and_then(|days| utc_date(Timestamp::now()).checked_sub(days))
            .ok()
        else {
            // Longer than any calendar
            return Ok(0);
        };
        let mut deleted_count = 0;

        for entry in fs::read_dir(&self.data_dir)? {
            let path = entry?.path();
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            let is_old = Date::strptime("%Y-%m-%d", &*name).is_ok_and(|date| date < cutoff_date);
            if !is_old || !path.is_dir() {
                continue;
            }
            // One that can't be deleted must not keep all the others.
            match fs::remove_dir_all(&path) {
                Ok(()) => {
                    deleted_count += 1;
                    info!("Deleted old snapshot directory: {name}");
                }
                Err(e) => warn!("Failed to delete {name}: {e}"),
            }
        }

        Ok(deleted_count)
    }

    /// Extracts timestamp from snapshot filename
    fn extract_timestamp_from_filename(path: &Path) -> Option<i64> {
        let (_, timestamp) = path.file_stem()?.to_str()?.rsplit_once('_')?;
        timestamp.parse().ok()
    }
}

/// Writes under another name first, so that a crash or a full disk never leaves half a file.
fn write_whole(path: &Path, contents: &str) -> std::io::Result<()> {
    let temporary_path = path.with_extension("json.tmp");
    let written = File::create(&temporary_path)
        .and_then(|mut file| {
            file.write_all(contents.as_bytes())?;
            file.sync_all()
        })
        .and_then(|()| fs::rename(&temporary_path, path));
    if written.is_err() {
        // On a full disk every collection would leave another one.
        if let Err(e) = fs::remove_file(&temporary_path) {
            debug!(
                "Failed to remove {path}: {e}",
                path = temporary_path.display()
            );
        }
    }
    written
}

fn utc_date(time: Timestamp) -> Date {
    Offset::UTC.to_datetime(time).date()
}

/// Rebuilds the map from its sorted entries, which fills its nodes completely. Filled one by one
/// they stay about half empty, and a day has thousands of snapshots.
pub(crate) fn compact(mut snapshot: MempoolSnapshot) -> MempoolSnapshot {
    snapshot.bucketed_weights = snapshot.bucketed_weights.into_iter().collect();
    snapshot
}

#[cfg(test)]
mod tests {
    use super::*;
    use jiff::SignedDuration;
    use pretty_assertions::assert_eq;
    use std::os::unix::fs::PermissionsExt;
    use tempfile::TempDir;

    fn store() -> (SnapshotStore, TempDir) {
        let dir = TempDir::new().unwrap();
        (SnapshotStore::new(dir.path()).unwrap(), dir)
    }

    fn snapshot(block_height: u32, timestamp: Timestamp) -> MempoolSnapshot {
        MempoolSnapshot::new(block_height, timestamp, [(-5, 700), (230, 400)].into())
    }

    fn time(text: &str) -> Timestamp {
        text.parse().unwrap()
    }

    const DAY: SignedDuration = SignedDuration::from_hours(24);

    fn heights(snapshots: Vec<MempoolSnapshot>) -> Vec<u32> {
        snapshots.iter().map(|s| s.block_height).collect()
    }

    #[test]
    fn snapshots_are_stored_and_read_by_utc_date() {
        let (store, dir) = store();
        let midnight = time("2026-06-15T00:00:00Z");
        // The day boundary of every timezone lies within these two days.
        for hour in (-24..24).rev() {
            let time = midnight + SignedDuration::from_hours(hour);
            store
                .save_snapshot(&snapshot((100 + hour) as u32, time))
                .unwrap();
        }
        // The hours before and after midnight, which are one local date west and east of UTC
        assert!(dir.path().join("2026-06-14/99_1781478000.json").is_file());
        assert!(dir.path().join("2026-06-15/100_1781481600.json").is_file());
        for hour in -24..23 {
            let start = midnight + SignedDuration::from_hours(hour);
            let read = store
                .get_snapshots(start, start + SignedDuration::from_hours(1))
                .unwrap();
            let first = (100 + hour) as u32;
            assert_eq!(heights(read), [first, first + 1]);
        }
    }

    #[test]
    fn unreadable_files_are_skipped() {
        let (store, dir) = store();
        let time = time("2026-06-15T12:00:00Z");
        store.save_snapshot(&snapshot(100, time)).unwrap();
        let day = dir.path().join("2026-06-15");
        let whole = fs::read(day.join(format!("100_{}.json", time.as_second()))).unwrap();
        let name = |height: u32| day.join(format!("{height}_{}.json", time.as_second()));
        fs::write(name(101), &whole[..whole.len() / 2]).unwrap();
        fs::write(name(102), "").unwrap();
        fs::write(name(103), b"\xff\xfe").unwrap();
        fs::create_dir(name(104)).unwrap();
        fs::write(day.join(format!("105_{}.json", i64::MAX)), &whole).unwrap();
        fs::write(day.join("notes.json"), "{}").unwrap();
        fs::write(name(106).with_extension("json.tmp"), &whole).unwrap();
        let read = store.get_snapshots(time - DAY, time).unwrap();
        assert_eq!(heights(read), [100]);
    }

    #[test]
    fn a_day_that_cannot_be_opened_does_not_hide_the_others() {
        let (store, dir) = store();
        let time = time("2026-06-15T12:00:00Z");
        for (height, time) in [(100, time - DAY), (101, time)] {
            store.save_snapshot(&snapshot(height, time)).unwrap();
        }
        let closed = dir.path().join("2026-06-14");
        fs::set_permissions(&closed, fs::Permissions::from_mode(0o000)).unwrap();
        let root = fs::read_dir(&closed).is_ok();
        let read = store.get_snapshots(time - DAY, time).unwrap();
        fs::set_permissions(&closed, fs::Permissions::from_mode(0o700)).unwrap();
        // Nothing is closed to root.
        assert_eq!(heights(read), if root { vec![100, 101] } else { vec![101] });
    }

    #[test]
    fn saving_never_changes_a_file_in_place() {
        let (store, dir) = store();
        let time = time("2026-06-15T12:00:00Z");
        store.save_snapshot(&snapshot(100, time)).unwrap();
        let day = dir.path().join("2026-06-15");
        let (path, link) = (
            day.join(format!("100_{}.json", time.as_second())),
            day.join("link"),
        );
        fs::hard_link(&path, &link).unwrap();
        let before = fs::read(&link).unwrap();
        store
            .save_snapshot(&MempoolSnapshot::empty(100, time))
            .unwrap();
        assert_eq!(fs::read(&link).unwrap(), before);
        assert!(fs::read(&path).unwrap() != before);
        assert_eq!(fs::read_dir(&day).unwrap().count(), 2);
    }

    #[test]
    fn a_snapshot_that_cannot_be_saved_leaves_nothing_behind() {
        let (store, dir) = store();
        let time = time("2026-06-15T12:00:00Z");
        let day = dir.path().join("2026-06-15");
        // No file can take the place of a folder.
        fs::create_dir_all(day.join(format!("100_{}.json", time.as_second()))).unwrap();
        assert!(store.save_snapshot(&snapshot(100, time)).is_err());
        assert_eq!(fs::read_dir(&day).unwrap().count(), 1);
    }

    #[test]
    fn a_folder_keeps_the_network_that_used_it_first() {
        let (store, dir) = store();
        assert_eq!(store.known_chain(), None);
        assert_eq!(store.chain("signet").unwrap(), "signet");
        assert_eq!(store.known_chain(), Some("signet"));
        assert_eq!(store.chain("main").unwrap(), "signet");
        let restarted = || SnapshotStore::new(dir.path()).unwrap();
        assert_eq!(restarted().known_chain(), Some("signet"));
        assert_eq!(restarted().chain("main").unwrap(), "signet");
        // Written by hand
        fs::write(dir.path().join("chain"), "main\n").unwrap();
        assert_eq!(restarted().chain("signet").unwrap(), "main");
        // A damaged file is not shown to anyone, and can be repaired before the first collection.
        fs::write(dir.path().join("chain"), "private").unwrap();
        let (damaged, repaired) = (restarted(), restarted());
        assert_eq!(damaged.known_chain(), None);
        assert_eq!(damaged.chain("main").unwrap(), "private");
        assert_eq!(damaged.known_chain(), None);
        fs::write(dir.path().join("chain"), "main").unwrap();
        assert_eq!(repaired.chain("main").unwrap(), "main");
        // The snapshots may be from another network.
        fs::remove_file(dir.path().join("chain")).unwrap();
        fs::create_dir(dir.path().join("chain")).unwrap();
        assert!(restarted().chain("signet").is_err());
        // A disk that can't be written doesn't stop the fees.
        let store = restarted();
        fs::remove_dir_all(dir.path()).unwrap();
        assert_eq!(store.chain("signet").unwrap(), "signet");
        // The network is noted as soon as the disk can be written again.
        fs::create_dir(dir.path()).unwrap();
        assert_eq!(store.chain("main").unwrap(), "signet");
        assert_eq!(restarted().chain("main").unwrap(), "signet");
    }

    #[test]
    fn files_of_earlier_versions_still_load() {
        let (store, dir) = store();
        let day = dir.path().join("2026-04-17");
        fs::create_dir(&day).unwrap();
        // Earlier versions had buckets up to 10,000.
        let old = r#"{
  "block_height": 850000,
  "timestamp": "2026-04-17T12:00:00.123456789Z",
  "bucketed_weights": {
    "-230": 2000,
    "0": 4000,
    "1612": 400
  }
}"#;
        fs::write(day.join("850000_1776427200.json"), old).unwrap();
        let time = time("2026-04-17T12:00:00Z");
        let read = store.get_snapshots(time, time).unwrap();
        assert_eq!(read.len(), 1);
        assert_eq!(read[0].timestamp.subsec_nanosecond(), 123_456_789);
        assert_eq!(
            read[0].bucketed_weights,
            [(-230, 2000), (0, 4000), (1612, 400)].into()
        );
    }

    #[test]
    fn cleanup_removes_only_old_dates() {
        let (store, dir) = store();
        let now = Timestamp::now();
        for days in [0, 2, 3, 4, 40] {
            store
                .save_snapshot(&snapshot(days as u32, now - DAY * days))
                .unwrap();
        }
        fs::create_dir(dir.path().join("not-a-date")).unwrap();
        assert_eq!(store.cleanup_old_snapshots(2).unwrap(), 3);
        let left = store.get_snapshots(now - DAY * 50, now).unwrap();
        assert_eq!(heights(left), [2, 0]);
        assert_eq!(store.cleanup_old_snapshots(i64::MAX).unwrap(), 0);
        assert!(dir.path().join("not-a-date").exists());
    }

    #[test]
    fn a_folder_that_cannot_be_deleted_does_not_keep_the_others() {
        let (store, dir) = store();
        let path = |day: usize| dir.path().join(format!("2020-01-{day:02}"));
        let set_mode = |day: usize, mode: u32| {
            fs::set_permissions(path(day), fs::Permissions::from_mode(mode)).unwrap();
        };
        for day in 1..=20 {
            fs::create_dir(path(day)).unwrap();
            fs::write(path(day).join("file"), "").unwrap();
        }
        (1..=10).for_each(|day| set_mode(day, 0o500));
        let result = store.cleanup_old_snapshots(2);
        // So that the test can remove them
        (1..=10)
            .filter(|day| path(*day).exists())
            .for_each(|day| set_mode(day, 0o700));
        assert!(result.unwrap() >= 10);
        assert!((11..=20).all(|day| !path(day).exists()));
    }

    #[test]
    fn a_data_directory_that_cannot_be_made_is_an_error() {
        let (_, dir) = store();
        let file = dir.path().join("file");
        fs::write(&file, "").unwrap();
        assert!(SnapshotStore::new(file.join("data")).is_err());
    }
}
