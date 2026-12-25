//! Bitcoin Augur Server - HTTP API for fee estimation service

use anyhow::{Context, Result};
use bitcoin_augur::FeeEstimator;
use clap::Parser;
use std::sync::Arc;
use std::time::Duration;
use tokio::runtime::Runtime;
use tracing::{error, info};
use tracing_subscriber::{layer::SubscriberExt, util::SubscriberInitExt, EnvFilter};

use bitcoin_augur_server::{
    bitcoin::{BitcoinClient, BitcoinRpcClient, MockBitcoinClient},
    cli::Cli,
    config::{load_address, AppConfig},
    persistence::SnapshotStore,
    server::{check_health, create_app, run_server, shutdown_signal},
    service::MempoolCollector,
};

fn main() -> Result<()> {
    let cli = Cli::parse();
    if cli.health_check {
        let (host, port) = load_address(&cli, &|name| std::env::var_os(name))?;
        return check_health(&host, port);
    }
    let runtime = Runtime::new().context("Failed to start the async runtime")?;
    let result = runtime.block_on(run(cli));
    // Don't wait long for work that can't be interrupted, such as a slow disk or name lookup.
    runtime.shutdown_timeout(Duration::from_secs(2));
    result
}

async fn run(cli: Cli) -> Result<()> {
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

    let mut shutdown = Box::pin(shutdown_signal().context("Failed to listen for signals")?);

    // Passwords are redacted in debug output
    let version = env!("CARGO_PKG_VERSION");
    info!("Bitcoin Augur Server {version} starting with {config:?}");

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
    tokio::select! {
        () = &mut shutdown => return Ok(()),
        result = collector.load_history(config.init_from_store) => if let Err(e) = result {
            error!("Failed to load stored snapshots, starting without them: {e}");
        }
    }

    tokio::spawn(collector.clone().run());
    tokio::spawn(collector.clone().run_cleanup(config.cleanup_days));

    // Create and run HTTP server
    let app = create_app(collector);

    run_server(app, &config.host, config.port, shutdown)
        .await
        .context("Failed to run HTTP server")?;

    info!("Bitcoin Augur Server shut down");

    Ok(())
}
