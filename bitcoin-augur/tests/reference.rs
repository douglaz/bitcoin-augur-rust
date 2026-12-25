//! Compares every quote with the recorded answers of Block's Augur 0.3.3.
//! See `reference/README.md` for how the answers were made.

#[path = "reference/scenarios.rs"]
mod scenarios;

use bitcoin_augur::FeeEstimator;
use std::collections::BTreeMap;

const ANSWERS: &str = include_str!("reference/answers-0.3.3.tsv");

type Answers<'a> = BTreeMap<(&'a str, &'a str), BTreeMap<u32, Vec<Option<f64>>>>;

/// (floor, scenario) -> block target -> fee per confidence level.
fn recorded() -> Answers<'static> {
    let mut answers = Answers::new();
    for line in ANSWERS.lines().skip(1) {
        let fields: Vec<&str> = line.split('\t').collect();
        let fees = fields[3..].iter().map(|fee| fee.parse().ok()).collect();
        answers
            .entry((fields[0], fields[1]))
            .or_default()
            .insert(fields[2].parse().unwrap(), fees);
    }
    answers
}

#[test]
fn every_quote_equals_the_recorded_answer() {
    let mut answers = recorded();
    let scenarios = scenarios::all();
    assert_eq!(answers.len(), 2 * scenarios.len());
    let mut differences = Vec::new();
    for (floor, min_fee_rate) in [("1.0", 1.0), ("0.1", 0.1)] {
        let estimator = FeeEstimator::new().with_min_fee_rate(min_fee_rate).unwrap();
        for scenario in &scenarios {
            let id = scenario.id.as_str();
            let snapshots: Vec<_> = scenario
                .snapshots
                .iter()
                .map(|s| s.to_mempool_snapshot())
                .collect();
            let actual = estimator
                .calculate_estimates(&snapshots, scenario.target)
                .unwrap();
            let expected = answers.remove(&(floor, id)).unwrap();
            for blocks in actual.get_available_block_targets() {
                assert!(expected.contains_key(&blocks), "{id}: {blocks} blocks");
            }
            for (blocks, fees) in expected {
                assert_eq!(fees.len(), FeeEstimator::DEFAULT_PROBABILITIES.len());
                for (&probability, fee) in FeeEstimator::DEFAULT_PROBABILITIES.iter().zip(fees) {
                    let quote = actual.get_fee_rate(blocks, probability);
                    let equal = match (quote, fee) {
                        (Some(quote), Some(fee)) => ((quote - fee) / fee).abs() < 1e-9,
                        (quote, fee) => quote == fee,
                    };
                    if !equal {
                        differences.push(format!(
                            "floor {floor}, {id}, {blocks} blocks, {probability}: {quote:?}, Block {fee:?}"
                        ));
                    }
                }
            }
        }
    }
    assert!(
        differences.is_empty(),
        "{count} differences, first: {first:#?}",
        count = differences.len(),
        first = &differences[..differences.len().min(10)]
    );
}

/// Writes the input for `reference/regenerate.sh` to the path in `SCENARIOS`.
#[test]
#[ignore = "only used to record new answers"]
fn write_scenarios() {
    let path = std::env::var("SCENARIOS").expect("SCENARIOS is the file to write");
    std::fs::write(path, scenarios::to_text(&scenarios::all())).unwrap();
}
