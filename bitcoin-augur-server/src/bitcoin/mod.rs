//! Bitcoin Core RPC client module for fetching mempool data

mod rpc_client;

use bitcoin_augur::MempoolTransaction;
use jiff::Timestamp;

pub use rpc_client::{BitcoinRpcClient, BitcoinRpcConfig, RpcAuth, RpcError};

/// What a node says about its mempool
#[derive(Debug, PartialEq)]
pub struct Mempool {
    /// The network, such as `main` or `signet`
    pub chain: String,
    pub height: u32,
    /// When the node was asked for the list of transactions
    pub time: Timestamp,
    /// The lowest fee rate in sat/vB that the node accepts now. It rises when the mempool is full.
    pub min_fee_rate: f64,
    pub transactions: Vec<MempoolTransaction>,
}

/// Where the mempool comes from
pub enum BitcoinClient {
    Real(BitcoinRpcClient),
    /// The invented data of test mode
    Mock,
}

impl BitcoinClient {
    /// Gets the network, the current block height and all mempool transactions.
    pub async fn get_mempool(&self) -> Result<Mempool, RpcError> {
        match self {
            Self::Real(client) => client.get_mempool().await,
            Self::Mock => Ok(Mempool {
                chain: "test mode".to_string(),
                height: 850_000,
                time: Timestamp::now(),
                min_fee_rate: 0.0,
                // 4, 8 and 12 sat/vB
                transactions: [2000, 4000, 6000]
                    .map(|fee| MempoolTransaction::new(2000, fee))
                    .into(),
            }),
        }
    }
}
