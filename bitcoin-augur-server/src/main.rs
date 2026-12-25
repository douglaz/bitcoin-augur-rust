//! Bitcoin Augur Server - HTTP API for fee estimation service

use anyhow::{Context, Result};
use bitcoin_augur::FeeEstimator;
use clap::Parser;
use std::sync::Arc;
use tracing::{error, info};
use tracing_subscriber::{layer::SubscriberExt, util::SubscriberInitExt, EnvFilter};

use bitcoin_augur_server::{
    bitcoin::{BitcoinClient, BitcoinRpcClient, MockBitcoinClient},
    cli::Cli,
    config::AppConfig,
    persistence::SnapshotStore,
    server::{create_app, run_server},
    service::MempoolCollector,
};

#[tokio::main]
async fn main() -> Result<()> {
    // Parse CLI arguments
    let cli = Cli::parse();

    let config = AppConfig::load(&cli, &|name| std::env::var_os(name))
        .context("Failed to load configuration")?;

    // Initialize tracing to stderr
    let filter = EnvFilter::try_new(&config.log_filter).context("Invalid log filter")?;
    tracing_subscriber::registry()
        .with(filter)
        .with(
            tracing_subscriber::fmt::layer()
                .with_writer(std::io::stderr)
                .with_target(false)
                .compact(),
        )
        .init();

    // Passwords are redacted in debug output
    info!("Bitcoin Augur Server starting with {config:?}");

    let bitcoin_client = if config.test_mode {
        info!("Running in test mode - using mock Bitcoin client");
        BitcoinClient::Mock(MockBitcoinClient::new())
    } else {
        BitcoinClient::Real(
            BitcoinRpcClient::new(config.bitcoin_rpc).context("Failed to set up the RPC client")?,
        )
    };

    // Initialize persistence store
    let snapshot_store = SnapshotStore::new(&config.data_directory)
        .context("Failed to initialize snapshot store")?;

    // Initialize fee estimator
    let fee_estimator = FeeEstimator::new()
        .with_min_fee_rate(config.min_fee_rate)
        .context("Invalid minimum fee rate (--min-fee-rate, collector.min_fee_rate)")?;

    // Create mempool collector
    let collector = Arc::new(MempoolCollector::new(
        bitcoin_client,
        snapshot_store,
        fee_estimator,
        config.interval,
    ));
    if let Err(e) = collector.load_history(config.init_from_store).await {
        error!("Failed to load stored snapshots, starting without them: {e}");
    }

    tokio::spawn(collector.clone().run());
    tokio::spawn(collector.clone().run_cleanup(config.cleanup_days));

    // Create and run HTTP server
    let app = create_app(collector);

    run_server(app, config.host, config.port)
        .await
        .context("Failed to run HTTP server")?;

    info!("Bitcoin Augur Server shut down");

    Ok(())
}
