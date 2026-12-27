use bitcoin_augur::MempoolSnapshot;
use jiff::{civil::Date, tz::Offset, Span, Timestamp, ToSpan};
use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Duration;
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

        write_whole(&file_path, &serde_json::to_string(snapshot)?)?;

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
        let files = self.files(start, end)?.into_values().flatten();
        let mut snapshots: Vec<_> = files.filter_map(|(_, path)| read(&path)).collect();
        snapshots.sort_by_key(|s| (s.timestamp, s.block_height));

        debug!(
            "Retrieved {count} snapshots from {start} to {end}",
            count = snapshots.len()
        );

        Ok(snapshots)
    }

    /// Like `get_snapshots`, but reads only what an estimate compares, typically about a tenth
    /// of the files at one every 30 seconds: of every block height the last snapshot, and the first one in each of the `windows` before the
    /// latest snapshot of all.
    pub fn get_compared_snapshots(
        &self,
        start: Timestamp,
        end: Timestamp,
        windows: [Duration; 2],
    ) -> Result<Vec<MempoolSnapshot>, PersistenceError> {
        let mut heights = self.files(start, end)?;
        let mut snapshots = Vec::new();
        for files in heights.values_mut() {
            files.sort();
            snapshots.extend(std::iter::from_fn(|| files.pop()).find_map(|(_, path)| read(&path)));
        }
        if let Some(latest) = snapshots.iter().map(|s| s.timestamp).max() {
            for (files, window) in heights.values().flat_map(|f| windows.map(|w| (f, w))) {
                let start = latest - window;
                // The names have whole seconds, so the first one may still be too early.
                let first = files.partition_point(|(second, _)| *second < start.as_second());
                let mut read = files[first..].iter().filter_map(|(_, path)| read(path));
                snapshots.extend(read.find(|s| s.timestamp >= start));
            }
        }
        snapshots.sort_by_key(|s| (s.timestamp, s.block_height));
        Ok(snapshots)
    }

    /// The files of a time range with their second, by the block height in their name
    fn files(
        &self,
        start: Timestamp,
        end: Timestamp,
    ) -> Result<BTreeMap<String, Vec<(i64, PathBuf)>>, PersistenceError> {
        let mut files: BTreeMap<_, Vec<_>> = BTreeMap::new();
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
                if path.extension().is_none_or(|extension| extension != "json") {
                    continue;
                }
                let Some((height, second)) = parse_name(&path) else {
                    continue;
                };
                if (start.as_second()..=end.as_second()).contains(&second) {
                    files.entry(height).or_default().push((second, path));
                }
            }
        }
        Ok(files)
    }

    fn date_dir(&self, time: Timestamp) -> PathBuf {
        self.data_dir.join(utc_date(time).to_string())
    }

    /// Deletes the snapshots of days before the last `days_to_keep`, but never those of yesterday,
    /// which a restart needs
    pub fn cleanup_old_snapshots(&self, days_to_keep: i64) -> Result<usize, PersistenceError> {
        let Some(cutoff_date) = Span::new()
            .try_days(days_to_keep.max(1))
            .and_then(|days| utc_date(Timestamp::now()).checked_sub(days))
            .ok()
        else {
            // Longer than any calendar
            return Ok(0);
        };
        let mut days = Vec::new();
        for entry in fs::read_dir(&self.data_dir)? {
            let path = entry?.path();
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            if let Ok(date) = Date::strptime("%Y-%m-%d", &*name) {
                days.push((date, path));
            }
        }
        days.retain(|(_, path)| path.is_dir());
        // With a clock that is far ahead all of them would look old.
        if !days.is_empty() && days.iter().all(|(date, _)| *date < cutoff_date) {
            warn!("Deleted no old snapshots, because there are none since {cutoff_date}");
            return Ok(0);
        }

        let mut deleted_count = 0;
        for (date, path) in days.iter().filter(|(date, _)| *date < cutoff_date) {
            // One that can't be deleted must not keep all the others.
            match fs::remove_dir_all(path) {
                Ok(()) => {
                    deleted_count += 1;
                    info!("Deleted old snapshot directory: {date}");
                }
                Err(e) => warn!("Failed to delete {date}: {e}"),
            }
        }

        Ok(deleted_count)
    }
}

/// The block height and the second in the name of a snapshot's file
fn parse_name(path: &Path) -> Option<(String, i64)> {
    let (height, second) = path.file_stem()?.to_str()?.rsplit_once('_')?;
    Some((height.to_string(), second.parse().ok()?))
}

/// Reads a snapshot, or logs why it can't
fn read(path: &Path) -> Option<MempoolSnapshot> {
    let snapshot = fs::read(path)
        .map_err(PersistenceError::from)
        .and_then(|json| Ok(serde_json::from_slice(&json)?));
    match snapshot {
        Ok(snapshot) => Some(compact(snapshot)),
        Err(e) => {
            warn!("Skipping snapshot {path}: {e}", path = path.display());
            None
        }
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
    fn the_compared_snapshots_give_the_fees_of_all() {
        let (store, dir) = store();
        let end = time("2026-06-15T12:00:00.700Z");
        let windows = [Duration::from_secs(30 * 60), Duration::from_secs(86_400)];
        // Every two minutes, but always a bit off the second, and a block every 18 minutes. Some old
        // heights come again among the later ones, as after a clock that was set back.
        let mut files = Vec::new();
        for n in 0..=720_i64 {
            let time = end - SignedDuration::from_millis(n * 120_000 + (n * 7919) % 1000);
            let back = if n % 50 == 3 { 40 } else { 0 };
            let height = (900 - n / 9 - back) as u32;
            let weights = [
                (n as i32 % 300, 9_000_000 + n as u64 * 50_000),
                (400, 72_000_000 - n as u64 * 90_000),
            ];
            let snapshot = MempoolSnapshot::new(height, time, weights.into());
            store.save_snapshot(&snapshot).unwrap();
            files.push(dir.path().join(format!(
                "{}/{height}_{}.json",
                utc_date(time),
                time.as_second()
            )));
        }
        // In the second in which the short window starts: before, after and exactly at its
        // start, and one exactly at the start of the long window
        let half_hour = end - windows[0];
        let ms = SignedDuration::from_millis;
        for (height, time, weight) in [
            (900, half_hour - ms(300), 0),
            (2000, half_hour + ms(200), 0),
            (2000, half_hour + ms(600_000), 90_000_000),
            (3000, half_hour, 0),
            (3000, half_hour + ms(500_000), 80_000_000),
            (821, end - windows[1], 0),
        ] {
            let bucket = 300 + height as i32 / 100;
            let snapshot = MempoolSnapshot::new(height, time, [(bucket, weight)].into());
            store.save_snapshot(&snapshot).unwrap();
        }
        let estimator = bitcoin_augur::FeeEstimator::new();
        let compare = |end: Timestamp| {
            let start = end - windows[1];
            let all = store.get_snapshots(start, end).unwrap();
            let compared = store.get_compared_snapshots(start, end, windows).unwrap();
            let fees = |snapshots: &[MempoolSnapshot]| {
                serde_json::to_value(estimator.calculate_estimates(snapshots, None).unwrap())
                    .unwrap()
            };
            assert_eq!(fees(&compared), fees(&all), "at {end}");
            (compared.len(), all.len())
        };
        for minutes in 0..12 {
            compare(end - SignedDuration::from_secs(minutes * 61));
        }
        let compared = store.get_compared_snapshots(end - DAY, end, windows);
        let times: Vec<_> = compared.unwrap().iter().map(|s| s.timestamp).collect();
        assert!(windows.iter().all(|w| times.contains(&(end - *w))));
        let (read, all) = compare(end);
        assert!(read * 3 < all, "{read} of {all}");
        // Damaged files next to whole ones, the newest of all among them
        for file in files.iter().step_by(3) {
            fs::write(file, "{").unwrap();
        }
        for minutes in 0..12 {
            compare(end - SignedDuration::from_secs(minutes * 61));
        }
        let none = store.get_compared_snapshots(end + DAY, end + DAY, windows);
        assert!(none.unwrap().is_empty());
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
    fn cleanup_keeps_yesterday_and_everything_when_nothing_is_new() {
        let now = Timestamp::now();
        for (days, keep, expected) in [
            ([0, 1, 2], 0, vec![1, 0]),
            // As with a clock that is ten days ahead
            ([10, 11, 50], 5, vec![50, 11, 10]),
        ] {
            let (store, _dir) = store();
            for day in days {
                let snapshot = snapshot(day as u32, now - DAY * day);
                store.save_snapshot(&snapshot).unwrap();
            }
            store.cleanup_old_snapshots(keep).unwrap();
            assert_eq!(
                heights(store.get_snapshots(now - DAY * 60, now).unwrap()),
                expected
            );
        }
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
        store.save_snapshot(&snapshot(1, Timestamp::now())).unwrap();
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
