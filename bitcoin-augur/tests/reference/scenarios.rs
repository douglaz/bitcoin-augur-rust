//! Deterministic mempool histories. The same histories go to Block's jar (as text, see
//! `to_text`) and to this library, so nothing but the jar's answers has to be stored.

use bitcoin_augur::{MempoolSnapshot, MempoolTransaction};
use chrono::DateTime;
use std::fmt::Write;

pub struct Scenario {
    pub id: String,
    /// Custom block target, or `None` for the default targets.
    pub target: Option<f64>,
    pub snapshots: Vec<Snapshot>,
}

#[derive(Clone)]
pub struct Snapshot {
    pub height: u32,
    pub time_ms: i64,
    pub pool: Pool,
}

#[derive(Clone)]
pub enum Pool {
    /// (weight, fee) pairs that still have to be bucketed.
    Transactions(Vec<(u64, u64)>),
    /// (bucket, weight) pairs, as read back from disk.
    Buckets(Vec<(i32, u64)>),
}

impl Snapshot {
    pub fn to_mempool_snapshot(&self) -> MempoolSnapshot {
        let time = DateTime::from_timestamp_millis(self.time_ms).unwrap();
        match &self.pool {
            Pool::Transactions(pool) => {
                let transactions = pool.iter().map(|&(w, f)| MempoolTransaction::new(w, f));
                MempoolSnapshot::from_transactions(transactions.collect(), self.height, time)
            }
            Pool::Buckets(pool) => {
                MempoolSnapshot::new(self.height, time, pool.iter().copied().collect())
            }
        }
    }
}

/// Xorshift, so the histories never depend on a crate's random number generator.
struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn range(&mut self, low: u64, high: u64) -> u64 {
        low + self.next() % (high - low + 1)
    }

    fn unit(&mut self) -> f64 {
        (self.next() % 1_000_000) as f64 / 1e6
    }
}

/// 360 histories in nine kinds, then 40 shaped like files on disk.
pub fn all() -> Vec<Scenario> {
    let mut random = Random(0x9E37_79B9_7F4A_7C15);
    let kinds = [
        "calm",
        "busy",
        "congested",
        "extreme",
        "subsat",
        "single",
        "two",
        "empty",
        "gap",
    ];
    let mut scenarios = Vec::new();
    for kind in kinds {
        for i in 0..40 {
            scenarios.push(from_transactions(kind, i, &mut random));
        }
    }
    for i in 0..40 {
        scenarios.push(stored(i, &mut random));
    }
    scenarios
}

fn from_transactions(kind: &str, i: u32, random: &mut Random) -> Scenario {
    let target = (i % 4 == 3).then(|| random.range(3, 144) as f64);
    let count = match kind {
        "single" => 1,
        "two" => 2,
        _ => random.range(6, 80),
    };
    let arrivals = match kind {
        "calm" => 6,
        "congested" => 60,
        "extreme" => 30,
        "empty" => 0,
        _ => 25,
    };
    let (mut time, mut height) = (1_760_000_000, 900_000);
    let mut pool: Vec<(u64, u64)> = Vec::new();
    let mut snapshots = Vec::new();
    for s in 0..count {
        if s > 0 {
            time += if kind == "gap" && s % 7 == 0 {
                20_000
            } else {
                random.range(20, 400) as i64
            };
            if random.range(0, 3) == 0 {
                // A block takes the best-paying third of the pool.
                height += 1;
                pool.sort_by_key(|&(w, f)| std::cmp::Reverse(Ratio(f, w)));
                pool.drain(..pool.len() / 3);
            }
        }
        for _ in 0..random.range(arrivals / 2, arrivals) {
            let weight = random.range(400, 300_000);
            let rate = match kind {
                "extreme" => (random.unit() * 11.0).exp(),
                "subsat" => 0.1 + random.unit() * 2.0,
                "congested" => 1.0 + (random.unit() * 5.0).exp(),
                _ => 1.0 + random.unit() * 30.0,
            };
            pool.push((weight, (rate * weight as f64 / 4.0).ceil() as u64));
        }
        snapshots.push(Snapshot {
            height,
            time_ms: time * 1000,
            pool: Pool::Transactions(pool.clone()),
        });
    }
    Scenario {
        id: format!("{kind}-{i}"),
        target,
        snapshots,
    }
}

/// Millisecond times, buckets below the floor and above the ceiling, fractional targets, and
/// snapshots handed over out of order.
fn stored(i: u32, random: &mut Random) -> Scenario {
    let target = (i % 2 == 1).then(|| 3.0 + random.unit() * 141.0);
    let (mut time_ms, mut height) = (1_760_000_000_000, 900_000);
    let mut weights = vec![0u64; 60];
    let mut snapshots = Vec::new();
    for _ in 0..random.range(6, 60) {
        time_ms += random.range(1, 600_000) as i64;
        if random.range(0, 3) == 0 {
            height += 1;
            for weight in weights.iter_mut().skip(random.range(10, 50) as usize) {
                *weight = 0;
            }
        }
        for _ in 0..8 {
            weights[random.range(0, 59) as usize] += random.range(1, 900_000);
        }
        let buckets = (-300..).step_by(26).zip(weights.iter().copied());
        snapshots.push(Snapshot {
            height,
            time_ms,
            pool: Pool::Buckets(buckets.filter(|&(_, weight)| weight > 0).collect()),
        });
    }
    snapshots.reverse();
    Scenario {
        id: format!("stored-{i}"),
        target,
        snapshots,
    }
}

/// Fee over weight, ordered without rounding.
#[derive(PartialEq, Eq)]
struct Ratio(u64, u64);

impl Ord for Ratio {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        (self.0 * other.1).cmp(&(other.0 * self.1))
    }
}

impl PartialOrd for Ratio {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

/// The input format of `Reference.java`.
#[allow(dead_code)]
pub fn to_text(scenarios: &[Scenario]) -> String {
    let mut text = String::new();
    for scenario in scenarios {
        let target = scenario.target.unwrap_or(0.0);
        writeln!(text, "S\t{id}\t{target}", id = scenario.id).unwrap();
        for snapshot in &scenario.snapshots {
            let Snapshot {
                height, time_ms, ..
            } = snapshot;
            writeln!(text, "N\t{height}\t{time_ms}").unwrap();
            match &snapshot.pool {
                Pool::Transactions(pool) => {
                    for (weight, fee) in pool {
                        writeln!(text, "T\t{weight}\t{fee}").unwrap();
                    }
                }
                Pool::Buckets(pool) => {
                    for (bucket, weight) in pool {
                        writeln!(text, "B\t{bucket}\t{weight}").unwrap();
                    }
                }
            }
        }
    }
    text
}
