use anyhow::{Context, Result};
use bitcoin_augur::{MempoolSnapshot, MempoolTransaction};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::path::Path;
use tracing::info;

/// Test vector for fee estimation
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TestVector {
    pub name: String,
    pub description: String,
    pub mempool_snapshots: Vec<MempoolSnapshotData>,
    pub expected_estimates: ExpectedEstimates,
}

/// Mempool snapshot data for test vectors
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MempoolSnapshotData {
    pub block_height: u64,
    pub timestamp: String,
    pub transactions: Vec<TransactionData>,
}

/// Transaction data for test vectors
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TransactionData {
    pub weight: u32,
    pub fee: u64,
    pub fee_rate: Option<f64>, // Optional, calculated if not provided
}

/// Expected estimates for validation
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExpectedEstimates {
    pub block_targets: Vec<ExpectedBlockTarget>,
}

/// Expected estimates for a specific block target
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExpectedBlockTarget {
    pub blocks: usize,
    pub probabilities: Vec<ExpectedProbability>,
}

/// Expected probability and fee rate
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExpectedProbability {
    pub probability: f64,
    pub fee_rate: Option<f64>,  // `None` when there must be no quote
    pub tolerance: Option<f64>, // Optional tolerance for comparison
}

/// Test vector runner
pub struct TestVectorRunner;

impl TestVectorRunner {
    /// Load test vectors from file
    pub async fn load_vectors(path: &Path) -> Result<Vec<TestVector>> {
        let content = tokio::fs::read_to_string(path)
            .await
            .with_context(|| format!("Failed to read test vectors from {path:?}"))?;

        serde_json::from_str(&content)
            .with_context(|| format!("Failed to parse test vectors from {path:?}"))
    }

    /// Test vectors with the answers of Block's Augur 0.3.3
    pub fn generate_default_vectors() -> Vec<TestVector> {
        let transactions = |count: u64| {
            (1..=count)
                .map(|i| TransactionData {
                    weight: 100_000,
                    fee: 25_000 * (2 + i % 40),
                    fee_rate: None,
                })
                .collect()
        };
        let first = MempoolSnapshotData {
            block_height: 850_000,
            timestamp: "2025-01-20T12:00:00Z".to_string(),
            transactions: transactions(60),
        };
        let second = MempoolSnapshotData {
            timestamp: "2025-01-20T12:10:00Z".to_string(),
            transactions: transactions(180),
            ..first.clone()
        };
        let expected = |fees: [[Option<f64>; 3]; 2]| ExpectedEstimates {
            block_targets: [3, 144]
                .into_iter()
                .zip(fees)
                .map(|(blocks, fees)| ExpectedBlockTarget {
                    blocks,
                    probabilities: [0.05, 0.50, 0.95]
                        .into_iter()
                        .zip(fees)
                        .map(|(probability, fee_rate)| ExpectedProbability {
                            probability,
                            fee_rate,
                            tolerance: None,
                        })
                        .collect(),
                })
                .collect(),
        };
        vec![
            TestVector {
                name: "first_snapshot".to_string(),
                description: "One snapshot says nothing about inflow, so no quote".to_string(),
                mempool_snapshots: vec![first.clone()],
                expected_estimates: expected([[None; 3]; 2]),
            },
            TestVector {
                name: "heavy_inflow".to_string(),
                description: "Three blocks' worth of new transactions in ten minutes".to_string(),
                mempool_snapshots: vec![first, second],
                expected_estimates: expected([
                    [
                        Some(25.279656970962893),
                        Some(33.44826778394491),
                        Some(39.2519058603045),
                    ],
                    [
                        Some(24.288427443094555),
                        Some(28.21912670540861),
                        Some(30.265244259400085),
                    ],
                ]),
            },
        ]
    }

    /// Run test vector
    pub fn run_vector(vector: &TestVector) -> Result<TestVectorResult> {
        info!("Running test vector: {name}", name = vector.name);

        let estimator = bitcoin_augur::FeeEstimator::new();

        // Convert test vector data to mempool snapshots
        let mut snapshots = Vec::new();
        for snapshot_data in &vector.mempool_snapshots {
            let transactions: Vec<MempoolTransaction> = snapshot_data
                .transactions
                .iter()
                .map(|tx| MempoolTransaction::new(tx.weight as u64, tx.fee))
                .collect();

            let timestamp = DateTime::parse_from_rfc3339(&snapshot_data.timestamp)
                .unwrap()
                .with_timezone(&Utc);

            snapshots.push(MempoolSnapshot::from_transactions(
                transactions,
                snapshot_data.block_height as u32,
                timestamp,
            ));
        }

        // Calculate estimates
        let estimates = estimator.calculate_estimates(&snapshots, None)?;

        // Validate against expected estimates
        let mut validations = Vec::new();
        for expected_target in &vector.expected_estimates.block_targets {
            for expected_prob in &expected_target.probabilities {
                let expected = expected_prob.fee_rate;
                let actual = estimates
                    .get_fee_rate(expected_target.blocks as u32, expected_prob.probability);
                let passed = match (expected, actual) {
                    (Some(expected), Some(actual)) => {
                        let tolerance = expected_prob.tolerance.unwrap_or(expected * 1e-9);
                        (actual - expected).abs() <= tolerance
                    }
                    (expected, actual) => expected == actual,
                };
                validations.push(ProbabilityValidation {
                    blocks: expected_target.blocks,
                    probability: expected_prob.probability,
                    expected,
                    actual,
                    passed,
                });
            }
        }

        let all_passed = validations.iter().all(|v| v.passed);

        Ok(TestVectorResult {
            name: vector.name.clone(),
            passed: all_passed,
            validations,
        })
    }

    /// Save test vectors to file
    pub async fn save_vectors(vectors: &[TestVector], path: &Path) -> Result<()> {
        let json = serde_json::to_string_pretty(vectors)?;
        tokio::fs::create_dir_all(path.parent().unwrap()).await?;
        tokio::fs::write(path, json).await?;
        Ok(())
    }
}

/// Test vector validation result
#[derive(Debug)]
pub struct TestVectorResult {
    pub name: String,
    pub passed: bool,
    pub validations: Vec<ProbabilityValidation>,
}

/// Individual probability validation
#[derive(Debug)]
pub struct ProbabilityValidation {
    pub blocks: usize,
    pub probability: f64,
    pub expected: Option<f64>,
    pub actual: Option<f64>,
    pub passed: bool,
}

impl TestVectorResult {
    pub fn print_summary(&self) {
        use colored::Colorize;

        let status = if self.passed {
            "PASSED".green()
        } else {
            "FAILED".red()
        };

        println!(
            "\nTest Vector: {name} [{status}]",
            name = self.name,
            status = status
        );
        println!("{separator}", separator = "-".repeat(60));

        for validation in &self.validations {
            let symbol = if validation.passed {
                "✓".green()
            } else {
                "✗".red()
            };

            let format_fee = |fee: Option<f64>| match fee {
                Some(fee) => format!("{fee:.4}"),
                None => "no quote".to_string(),
            };

            println!(
                "{symbol} Blocks: {blocks}, Prob: {prob:.2}, Expected: {expected}, Actual: {actual}",
                symbol = symbol,
                blocks = validation.blocks,
                prob = validation.probability,
                expected = format_fee(validation.expected),
                actual = format_fee(validation.actual)
            );
        }
    }
}
