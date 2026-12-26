//! Command-line flags

use clap::Parser;

/// Bitcoin Augur Server CLI
///
/// Every setting can also come from an environment variable or a configuration file. A flag wins
/// over the environment, the environment over the file, and the file over the default.
#[derive(Parser)]
#[command(author, version, about, long_about)]
pub struct Cli {
    // Server options
    /// Host to bind the server to [default: 0.0.0.0]
    #[arg(short = 'H', long)]
    pub host: Option<String>,

    /// Port to listen on [default: 8080]
    #[arg(short, long)]
    pub port: Option<u16>,

    // Bitcoin RPC options
    /// Bitcoin Core RPC URL [default: http://localhost:8332]
    #[arg(long)]
    pub rpc_url: Option<String>,

    /// Bitcoin Core RPC username
    #[arg(long)]
    pub rpc_username: Option<String>,

    /// Bitcoin Core RPC password. Other users of this machine can read flags, so prefer the
    /// environment variable AUGUR_BITCOIN_RPC_PASSWORD.
    #[arg(long)]
    pub rpc_password: Option<String>,

    /// Path to the Bitcoin Core cookie file [default without any credentials: ~/.bitcoin/.cookie]
    #[arg(long)]
    pub rpc_cookie_file: Option<String>,

    /// Seconds to wait for a connection to Bitcoin Core [default: 10]
    #[arg(long)]
    pub rpc_connect_timeout_secs: Option<u64>,

    /// Seconds to wait for the complete answer of Bitcoin Core. A full mempool takes it a while.
    /// [default: 120]
    #[arg(long)]
    pub rpc_timeout_secs: Option<u64>,

    // Data persistence
    /// Directory for storing mempool snapshots [default: mempool_data]
    #[arg(short, long)]
    pub data_dir: Option<String>,

    /// Days to keep old snapshots [default: 30]
    #[arg(long)]
    pub cleanup_days: Option<i64>,

    // Collection settings
    /// Mempool collection interval in seconds [default: 30]
    #[arg(long)]
    pub interval_secs: Option<u64>,

    /// Lowest fee rate to count and to quote, in sat/vB. Use the node's minimum relay fee rate,
    /// for example 0.1 for Bitcoin Core 29.1 or later. [default: 1]
    #[arg(long)]
    pub min_fee_rate: Option<f64>,

    // Test mode
    /// Enable test mode with mock Bitcoin client
    #[arg(long)]
    pub test_mode: bool,

    /// Accepted for compatibility. Test mode always uses mock data.
    #[arg(long)]
    pub use_mock_data: bool,

    // Logging
    /// Log filter, such as "debug" or "bitcoin_augur_server=debug,bitcoin_augur=info"
    /// [default: bitcoin_augur_server=info,bitcoin_augur=info]
    #[arg(long)]
    pub log_filter: Option<String>,

    // Existing options
    /// Serve fee estimates from stored snapshots until the first collection
    #[arg(long)]
    pub init_from_store: bool,

    /// Path to configuration file [default: augur.toml, augur.yaml and augur.json, if they exist]
    #[arg(short, long)]
    pub config: Option<String>,

    /// Ask the server that runs with the same host and port for its health, and exit. The status
    /// is 0 only when its fees can be trusted.
    #[arg(long)]
    pub health_check: bool,
}

impl Cli {
    /// Every setting by its key in the configuration file, with its value if the flag was given.
    pub fn settings(&self) -> Vec<(&'static str, Option<String>)> {
        fn text(value: &Option<impl ToString>) -> Option<String> {
            value.as_ref().map(ToString::to_string)
        }
        fn switch(given: bool) -> Option<String> {
            given.then(|| "true".to_string())
        }
        let interval_ms = self.interval_secs.map(|s| s.saturating_mul(1000));
        vec![
            ("server.host", self.host.clone()),
            ("server.port", text(&self.port)),
            ("bitcoin_rpc.url", self.rpc_url.clone()),
            ("bitcoin_rpc.username", self.rpc_username.clone()),
            ("bitcoin_rpc.password", self.rpc_password.clone()),
            ("bitcoin_rpc.cookie_file", self.rpc_cookie_file.clone()),
            (
                "bitcoin_rpc.connect_timeout_secs",
                text(&self.rpc_connect_timeout_secs),
            ),
            ("bitcoin_rpc.timeout_secs", text(&self.rpc_timeout_secs)),
            ("persistence.data_directory", self.data_dir.clone()),
            ("persistence.cleanup_days", text(&self.cleanup_days)),
            ("persistence.init_from_store", switch(self.init_from_store)),
            ("collector.interval_ms", text(&interval_ms)),
            ("collector.min_fee_rate", text(&self.min_fee_rate)),
            ("test_mode.enabled", switch(self.test_mode)),
            ("test_mode.use_mock_data", switch(self.use_mock_data)),
            ("log.filter", self.log_filter.clone()),
        ]
    }
}
