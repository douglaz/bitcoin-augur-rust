//! Bitcoin Core RPC client module for fetching mempool data

mod rpc_client;

use bitcoin_augur::MempoolTransaction;

pub use rpc_client::{BitcoinRpcClient, BitcoinRpcConfig, RpcAuth, RpcError};

/// Where the mempool comes from
pub enum BitcoinClient {
    Real(BitcoinRpcClient),
    /// The invented data of test mode
    Mock,
}

impl BitcoinClient {
    /// Gets the current block height and all mempool transactions.
    pub async fn get_height_and_mempool(&self) -> Result<(u32, Vec<MempoolTransaction>), RpcError> {
        match self {
            Self::Real(client) => client.get_height_and_mempool().await,
            Self::Mock => {
                // 4, 8 and 12 sat/vB
                let transactions = [2000, 4000, 6000].map(|fee| MempoolTransaction::new(2000, fee));
                Ok((850_000, transactions.into()))
            }
        }
    }
}
