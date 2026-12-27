use bitcoin_augur::{FeeEstimator, MempoolSnapshot, MempoolTransaction};
use criterion::{criterion_group, criterion_main, BenchmarkId, Criterion};
use jiff::Timestamp;
use std::time::Duration;

/// Generate multiple snapshots over time, two for each block so that there is inflow to simulate
fn generate_snapshot_history(
    num_snapshots: usize,
    txs_per_snapshot: usize,
) -> Vec<MempoolSnapshot> {
    let mut snapshots = Vec::with_capacity(num_snapshots);
    let mut base_time = Timestamp::now() - Duration::from_secs(24 * 60 * 60);
    let mut height = 800000;

    for i in 0..num_snapshots {
        let transactions: Vec<MempoolTransaction> = (0..txs_per_snapshot * (1 + i % 2))
            .map(|i| {
                let fee_rate = (i as f64 % 100.0) + 1.0;
                let weight = (1000 + (i % 4000)) as u64;
                let fee = (fee_rate * weight as f64 / 4.0) as u64;
                MempoolTransaction::new(weight, fee)
            })
            .collect();

        let snapshot = MempoolSnapshot::from_transactions(transactions, height, base_time);
        snapshots.push(snapshot);

        base_time += Duration::from_secs(10 * 60);
        height += i as u32 % 2;
    }

    snapshots
}

fn benchmark_fee_estimation(c: &mut Criterion) {
    let mut group = c.benchmark_group("fee_estimation");
    let estimator = FeeEstimator::new();
    for num_snapshots in [10, 50, 100, 144] {
        let snapshots = generate_snapshot_history(num_snapshots, 10000);
        let id = BenchmarkId::new("snapshots", num_snapshots);
        group.bench_function(id, |b| {
            b.iter(|| estimator.calculate_estimates(&snapshots, None));
        });
    }
    group.finish();
}

criterion_group!(benches, benchmark_fee_estimation);
criterion_main!(benches);
