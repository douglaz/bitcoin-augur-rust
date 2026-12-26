//! Recorded mempool histories and what Block's Augur 0.3.3 answers for them.

// Not every test program uses everything here.
#![allow(dead_code)]

#[path = "../../../bitcoin-augur/tests/reference/scenarios.rs"]
mod scenarios;

use bitcoin_augur_server::persistence::SnapshotStore;
use serde_json::{json, Value};

const ANSWERS: &str = include_str!("../../../bitcoin-augur/tests/reference/answers-0.3.3.tsv");

/// The recorded answers in the format of the API. Targets without any quote are left out.
pub fn recorded(floor: &str, id: &str) -> Value {
    let mut estimates = json!({});
    for line in ANSWERS.lines() {
        let fields: Vec<&str> = line.split('\t').collect();
        if fields[..2] != [floor, id] {
            continue;
        }
        let quotes = ["0.05", "0.20", "0.50", "0.80", "0.95"]
            .iter()
            .zip(&fields[3..]);
        for (probability, fee) in quotes {
            if let Ok(fee) = fee.parse::<f64>() {
                estimates[fields[2]]["probabilities"][probability]["fee_rate"] =
                    json!((fee * 1e4).round() / 1e4);
            }
        }
    }
    estimates
}

/// Stores a recorded history so that it ends at `end`, in seconds. Returns its block target.
pub fn store_history(store: &SnapshotStore, id: &str, end: i64) -> anyhow::Result<Option<f64>> {
    let scenario = scenarios::all().into_iter().find(|s| s.id == id).unwrap();
    let shift = end * 1000 - scenario.snapshots.last().unwrap().time_ms;
    for mut snapshot in scenario.snapshots {
        snapshot.time_ms += shift;
        store.save_snapshot(&snapshot.to_mempool_snapshot())?;
    }
    Ok(scenario.target)
}
