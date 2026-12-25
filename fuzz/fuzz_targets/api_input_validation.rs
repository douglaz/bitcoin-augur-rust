#![no_main]

use bitcoin_augur::{FeeEstimator, MempoolSnapshot};
use chrono::DateTime;
use libfuzzer_sys::fuzz_target;

// Fuzz the API endpoint parameter validation
fuzz_target!(|data: &[u8]| {
    if data.len() < 8 {
        return;
    }
    
    // Test num_blocks parameter validation
    let num_blocks = f64::from_le_bytes([
        data[0], data[1], data[2], data[3],
        data[4], data[5], data[6], data[7],
    ]);
    
    // Any number must be refused or answered, never crash
    let snapshots = [0, 60].map(|seconds| {
        let time = DateTime::from_timestamp(1_760_000_000 + seconds, 0).unwrap();
        MempoolSnapshot::empty(900_000, time)
    });
    let result = FeeEstimator::new().calculate_estimates(&snapshots, Some(num_blocks));
    assert_eq!(result.is_ok(), (3.0..=144.0).contains(&num_blocks));
    
    // Test timestamp parameter parsing
    if data.len() >= 16 {
        let timestamp = i64::from_le_bytes([
            data[8], data[9], data[10], data[11],
            data[12], data[13], data[14], data[15],
        ]);
        
        // This should handle any timestamp value without panicking
        let _ = DateTime::from_timestamp(timestamp, 0);
    }
});