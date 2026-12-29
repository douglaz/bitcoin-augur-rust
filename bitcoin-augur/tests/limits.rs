//! What the estimator refuses or withholds, some of it where Block's version answers.

use bitcoin_augur::{AugurError, FeeEstimate, FeeEstimator, MempoolSnapshot, MempoolTransaction};
use jiff::Timestamp;
use proptest::prelude::*;
use std::time::Duration;

const MINUTE: Duration = Duration::from_secs(60);
const HOUR: Duration = Duration::from_secs(60 * 60);

const NOT_A_FEE_TARGET: [f64; 7] = [
    f64::NAN,
    f64::INFINITY,
    f64::NEG_INFINITY,
    -6.0,
    0.0,
    144.5,
    1000.0,
];

fn start() -> Timestamp {
    Timestamp::from_second(1_760_000_000).unwrap()
}

/// Ten hours of heavy inflow at 2 to 41 sat/vB.
fn busy_history() -> Vec<MempoolSnapshot> {
    (0..120)
        .map(|i| {
            let transactions = (0..60 + i % 2 * 60)
                .map(|k| MempoolTransaction::new(100_000, 25_000 * (2 + k % 40)))
                .collect();
            let time = start() + MINUTE * 5 * i as u32;
            MempoolSnapshot::from_transactions(transactions, 900_000 + i as u32 / 2, time)
        })
        .collect()
}

fn estimator(probabilities: &[f64], targets: &[f64]) -> Result<FeeEstimator, AugurError> {
    FeeEstimator::with_config(
        probabilities.to_vec(),
        targets.to_vec(),
        MINUTE * 30,
        HOUR * 24,
    )
}

fn estimate(probabilities: &[f64], targets: &[f64]) -> FeeEstimate {
    let estimator = estimator(probabilities, targets).unwrap();
    estimator
        .calculate_estimates(&busy_history(), None)
        .unwrap()
}

#[test]
fn targets_the_model_does_not_cover_are_refused() {
    for target in NOT_A_FEE_TARGET {
        let result = FeeEstimator::new().calculate_estimates(&busy_history(), Some(target));
        assert!(
            matches!(result, Err(AugurError::InvalidParameter(_))),
            "{target}"
        );
        let result = estimator(&[0.5], &[6.0, target]);
        assert!(
            matches!(result, Err(AugurError::InvalidConfig(_))),
            "{target}"
        );
    }
    let two_blocks = FeeEstimator::new().calculate_estimates(&[], Some(2.0));
    assert!(matches!(two_blocks, Err(AugurError::InvalidParameter(_))));
}

#[test]
fn unusable_settings_are_refused() {
    for probability in [f64::NAN, f64::INFINITY, -0.1, 1.1] {
        assert!(
            estimator(&[0.5, probability], &[6.0]).is_err(),
            "{probability}"
        );
    }
    assert!(estimator(&[], &[6.0]).is_err());
    assert!(estimator(&[0.5], &[]).is_err());
    assert!(estimator(&[0.5], &[6.2, 12.0, 6.7]).is_err());
    for floor in [f64::NAN, f64::INFINITY, -1.0, 0.0, 22_027.0] {
        assert!(
            FeeEstimator::new().with_min_fee_rate(floor).is_err(),
            "{floor}"
        );
    }
}

#[test]
fn no_quote_where_no_block_is_expected() {
    // At 95% confidence no block is certain enough within 1 or 2 blocks' time. Block's version
    // answers with the minimum there, and lowers the 6-block answer to it.
    let fees = estimate(&[0.95], &[1.0, 2.0, 6.0]);
    assert_eq!(fees.get_available_block_targets(), [6]);
    let alone = estimate(&[0.95], &[6.0]).get_fee_rate(6, 0.95);
    assert_eq!(fees.get_fee_rate(6, 0.95), alone);
    assert!(alone > Some(1.0));
}

#[test]
fn the_order_of_custom_settings_does_not_matter() {
    let sorted = estimate(&[0.05, 0.5, 0.95], &[3.0, 12.0, 144.0]);
    let shuffled = estimate(&[0.95, 0.05, 0.5], &[144.0, 3.0, 12.0]);
    assert_eq!(sorted.estimates.len(), 3);
    assert_eq!(sorted.to_string(), shuffled.to_string());
    assert!(sorted.get_fee_rate(3, 0.5) > sorted.get_fee_rate(144, 0.5));
}

#[test]
fn custom_time_windows_change_a_quote() {
    // The first eight hours are quiet. A window that ends before them sees only the busy end.
    let history: Vec<_> = (0..120)
        .map(|i| {
            let new = if i < 96 { 10_000 } else { 3_000_000 };
            let buckets = [(100, 5_000_000 + i % 2 * new)].into();
            let time = start() + MINUTE * 5 * i as u32;
            MempoolSnapshot::new(900_000 + i as u32 / 2, time, buckets)
        })
        .collect();
    let quote = |short, long| {
        FeeEstimator::with_config(vec![0.5], vec![72.0], short, long)
            .unwrap()
            .calculate_estimates(&history, None)
            .unwrap()
            .get_fee_rate(72, 0.5)
    };
    let defaults = quote(MINUTE * 30, HOUR * 24);
    assert!(quote(MINUTE * 30, HOUR) > defaults);
    assert!(quote(HOUR * 10, HOUR * 24) < defaults);
    // No two snapshots of one block fit in a minute.
    assert_eq!(quote(MINUTE, HOUR * 24), None);
}

#[test]
fn a_fee_rate_between_two_buckets_goes_to_the_even_one() {
    // Exactly 384.5 in 64-bit arithmetic. Block's 0.3.3 says bucket 384.
    let transaction = MempoolTransaction::new(1_932_643, 22_591_961);
    let snapshot = MempoolSnapshot::from_transactions(vec![transaction], 900_000, start());
    assert_eq!(snapshot.bucketed_weights.keys().next(), Some(&384));
}

#[test]
fn a_transaction_without_a_fee_or_a_weight_is_not_counted() {
    let transactions = vec![
        MempoolTransaction::new(400, 0),
        MempoolTransaction::new(0, 400),
    ];
    let snapshot = MempoolSnapshot::from_transactions(transactions, 900_000, start());
    assert_eq!(snapshot.bucket_count(), 0);
}

#[test]
fn weights_beyond_any_mempool_do_not_overflow() {
    let transactions = vec![MempoolTransaction::new(u64::MAX, u64::MAX); 2];
    let mut snapshot = MempoolSnapshot::from_transactions(transactions, 900_000, start());
    assert_eq!(snapshot.total_weight(), u64::MAX);
    snapshot.bucketed_weights.insert(0, 1);
    assert_eq!(snapshot.total_weight(), u64::MAX);
}

#[test]
fn a_longer_wait_has_a_fee_when_a_shorter_one_has() {
    // 1.7 blocks of the highest fee rate in 10 minutes. At 5% confidence, 6 blocks in the time of 3
    // hold that, but 10 blocks in the time of 6 do not.
    let full = [(1000, 6_800_000)].into();
    let snapshots = [
        MempoolSnapshot::empty(900_000, start()),
        MempoolSnapshot::new(900_000, start() + Duration::from_secs(600), full),
        MempoolSnapshot::empty(900_002, start() + Duration::from_secs(605)),
    ];
    let estimator = FeeEstimator::new();
    let fees = estimator.calculate_estimates(&snapshots, None).unwrap();
    for &target in FeeEstimator::DEFAULT_BLOCK_TARGETS {
        assert_eq!(fees.get_fee_rate(target as u32, 0.05), Some(1.0));
    }
    let alone = estimator.calculate_estimates(&snapshots, Some(6.0));
    assert_eq!(alone.unwrap().get_fee_rate(6, 0.05), None);
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(100))]

    /// Whatever is on disk, there is no panic, and quotes stay in range and in order.
    #[test]
    fn any_snapshots_give_ordered_quotes_in_range(
        stored in prop::collection::vec(
            (
                0u32..4,
                0u64..7_200_000,
                prop::collection::btree_map(
                    prop_oneof![-300i32..1200, any::<i32>()],
                    prop_oneof![0u64..20_000_000, any::<u64>()],
                    0..30,
                ),
            ),
            1..20,
        ),
        floor in 0.05f64..5.0,
    ) {
        let snapshots: Vec<_> = stored
            .into_iter()
            .map(|(height, ms, buckets)| {
                MempoolSnapshot::new(height, start() + Duration::from_millis(ms), buckets)
            })
            .collect();
        let estimator = FeeEstimator::new().with_min_fee_rate(floor).unwrap();
        let fees = estimator.calculate_estimates(&snapshots, None).unwrap();
        for target in fees.estimates.values() {
            let quotes: Vec<f64> = target.probabilities.values().copied().collect();
            prop_assert!(quotes.iter().all(|fee| (floor..=22_027.0).contains(fee)));
            prop_assert!(quotes.is_sorted());
        }
        for &probability in FeeEstimator::DEFAULT_PROBABILITIES {
            let quotes = FeeEstimator::DEFAULT_BLOCK_TARGETS
                .iter()
                .map(|&t| fees.get_fee_rate(t as u32, probability).unwrap_or(f64::INFINITY));
            prop_assert!(quotes.is_sorted_by(|shorter, longer| shorter >= longer));
        }
    }
}
