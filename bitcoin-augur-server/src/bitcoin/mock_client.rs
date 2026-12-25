use super::RpcError;
use bitcoin_augur::MempoolTransaction;

/// Mock Bitcoin RPC client for testing
#[derive(Clone, Default)]
pub struct MockBitcoinClient;

impl MockBitcoinClient {
    pub fn new() -> Self {
        Self
    }

    /// Get current block height and mempool (returns mock data)
    pub async fn get_height_and_mempool(&self) -> Result<(u32, Vec<MempoolTransaction>), RpcError> {
        // Return mock block height and some simple transactions
        let transactions = vec![
            MempoolTransaction::new(2000, 2000), // 4 sat/vB
            MempoolTransaction::new(2000, 4000), // 8 sat/vB
            MempoolTransaction::new(2000, 6000), // 12 sat/vB
        ];
        Ok((850000, transactions))
    }
}
