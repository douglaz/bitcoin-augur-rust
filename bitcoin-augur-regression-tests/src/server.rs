use anyhow::{bail, ensure, Context, Result};
use bitcoin_augur::MempoolSnapshot;
use chrono::{DateTime, Utc};
use std::path::PathBuf;
use std::process::Stdio;
use std::time::Duration;
use tempfile::TempDir;
use tokio::process::{Child, Command};
use tokio::time::{sleep, timeout};
use tracing::{debug, info};

/// Manages a bitcoin-augur-server process for testing
pub struct ServerManager {
    process: Option<Child>,
    port: u16,
    binary_path: PathBuf,
    data_dir: TempDir,
}

impl ServerManager {
    /// Create a new server manager
    pub fn new(binary_path: PathBuf, port: u16) -> Result<Self> {
        Ok(Self {
            process: None,
            port,
            binary_path,
            data_dir: TempDir::new()?,
        })
    }

    /// Stores a history for the server to find, because one snapshot is not enough for a quote.
    ///
    /// Each of 13 blocks was watched for five minutes. The first twelve, hours ago, saw little
    /// inflow, the last one a lot. The saved answers follow from this and the mock mempool.
    fn write_history(&self) -> Result<()> {
        let now = Utc::now().timestamp();
        for block in 0..13_i64 {
            let last = block == 12;
            let start = now - if last { 25 * 60 } else { (14 - block) * 3600 };
            for (time, new) in [
                (start, 0),
                (start + 300, if last { 200_000 } else { 30_000 }),
            ] {
                let time = DateTime::from_timestamp(time, 0).context("Invalid time")?;
                let height = 849_987 + block as u32;
                let buckets = (70..400).step_by(10).map(|b| (b, 10_000 + new)).collect();
                let snapshot = MempoolSnapshot::new(height, time, buckets);

                let date_dir = self
                    .data_dir
                    .path()
                    .join(time.format("%Y-%m-%d").to_string());
                std::fs::create_dir_all(&date_dir)?;
                let name = format!("{height}_{timestamp}.json", timestamp = time.timestamp());
                std::fs::write(date_dir.join(name), serde_json::to_string(&snapshot)?)?;
            }
        }
        Ok(())
    }

    /// Start the server process
    pub async fn start(&mut self) -> Result<()> {
        ensure!(self.process.is_none(), "Server is already running");

        info!(
            "Starting bitcoin-augur-server on port {port}",
            port = self.port
        );

        self.write_history()?;

        // Start the server process with CLI arguments
        let mut cmd = Command::new(&self.binary_path);
        cmd.arg("--port")
            .arg(self.port.to_string())
            .arg("--host")
            .arg("127.0.0.1")
            .arg("--data-dir")
            .arg(self.data_dir.path())
            .arg("--test-mode")
            .arg("--use-mock-data")
            .arg("--log-filter")
            .arg("bitcoin_augur_server=info,bitcoin_augur=info")
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);

        let child = cmd.spawn().with_context(|| {
            format!(
                "Failed to start server from {path:?}",
                path = self.binary_path
            )
        })?;

        self.process = Some(child);

        // Wait for server to be ready
        self.wait_for_ready().await?;

        Ok(())
    }

    /// Stop the server process
    pub async fn stop(&mut self) -> Result<()> {
        if let Some(mut process) = self.process.take() {
            info!("Stopping bitcoin-augur-server");

            // Try graceful shutdown first
            process.kill().await.ok();

            // Wait a bit for process to terminate
            sleep(Duration::from_millis(500)).await;
        }
        Ok(())
    }

    /// Check if server is running
    #[allow(dead_code)]
    pub async fn is_running(&self) -> bool {
        // Try to connect to the health endpoint
        let url = format!("http://127.0.0.1:{port}/health", port = self.port);
        reqwest::get(&url).await.is_ok()
    }

    /// Wait until the server has fees
    async fn wait_for_ready(&self) -> Result<()> {
        let url = format!("http://127.0.0.1:{port}/fees", port = self.port);
        let max_wait = Duration::from_secs(30);
        let check_interval = Duration::from_millis(500);

        info!("Waiting for server to be ready at {url}");

        let start = std::time::Instant::now();
        loop {
            if start.elapsed() > max_wait {
                bail!("Server failed to start within {max_wait:?}");
            }

            match timeout(Duration::from_secs(1), reqwest::get(&url)).await {
                Ok(Ok(response)) if response.status().is_success() => {
                    info!("Server is ready");
                    return Ok(());
                }
                _ => {
                    debug!("Server not ready yet, retrying...");
                    sleep(check_interval).await;
                }
            }
        }
    }

    /// Get the server URL
    pub fn url(&self) -> String {
        format!("http://127.0.0.1:{port}", port = self.port)
    }
}

impl Drop for ServerManager {
    fn drop(&mut self) {
        // Ensure server is stopped when manager is dropped
        if let Some(mut process) = self.process.take() {
            let _ = process.start_kill();
        }
    }
}

/// Manager for reference implementation (Java)
pub struct ReferenceServerManager {
    process: Option<Child>,
    port: u16,
    jar_path: PathBuf,
    data_dir: PathBuf,
}

impl ReferenceServerManager {
    /// Create a new reference server manager
    pub fn new(jar_path: PathBuf, port: u16, data_dir: PathBuf) -> Self {
        Self {
            process: None,
            port,
            jar_path,
            data_dir,
        }
    }

    /// Start the reference server
    pub async fn start(&mut self) -> Result<()> {
        ensure!(
            self.process.is_none(),
            "Reference server is already running"
        );

        info!("Starting reference server on port {port}", port = self.port);

        // Create config for reference server
        let config_path = self.data_dir.join("reference-config.yaml");
        self.write_test_config(&config_path).await?;

        // Start the Java process
        let mut cmd = Command::new("java");
        cmd.arg("-jar")
            .arg(&self.jar_path)
            .env("APP_CONFIG", &config_path)
            .env("SERVER_PORT", self.port.to_string())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);

        let child = cmd.spawn().with_context(|| {
            format!(
                "Failed to start reference server from {path:?}",
                path = self.jar_path
            )
        })?;

        self.process = Some(child);

        // Wait for server to be ready
        self.wait_for_ready().await?;

        Ok(())
    }

    /// Stop the reference server
    pub async fn stop(&mut self) -> Result<()> {
        if let Some(mut process) = self.process.take() {
            info!("Stopping reference server");
            process.kill().await.ok();
            sleep(Duration::from_millis(500)).await;
        }
        Ok(())
    }

    /// Wait for server to be ready
    async fn wait_for_ready(&self) -> Result<()> {
        let url = format!("http://127.0.0.1:{port}/fees", port = self.port);
        let max_wait = Duration::from_secs(60); // Java server may take longer
        let check_interval = Duration::from_secs(1);

        info!("Waiting for reference server to be ready at {url}");

        let start = std::time::Instant::now();
        loop {
            if start.elapsed() > max_wait {
                bail!("Reference server failed to start within {max_wait:?}");
            }

            match timeout(Duration::from_secs(2), reqwest::get(&url)).await {
                Ok(Ok(response)) => {
                    // Reference server returns 503 when no data available (which is OK for startup)
                    if response.status().is_success() || response.status() == 503 {
                        info!("Reference server is ready");
                        return Ok(());
                    }
                }
                _ => {
                    debug!("Reference server not ready yet, retrying...");
                }
            }

            sleep(check_interval).await;
        }
    }

    /// Write test configuration for reference server
    async fn write_test_config(&self, path: &PathBuf) -> Result<()> {
        let config = format!(
            r#"# Test configuration for reference server
server:
  port: {port}
  host: "127.0.0.1"

mempool:
  refreshIntervalSecs: 5
  dataPath: "{data_path}"
  maxSnapshots: 100

bitcoin:
  rpcUrl: "http://localhost:38332"
  rpcUser: "test"
  rpcPassword: "test"

logging:
  level: "INFO"
"#,
            port = self.port,
            data_path = self.data_dir.join("mempool-ref").display()
        );

        tokio::fs::create_dir_all(path.parent().unwrap()).await?;
        tokio::fs::write(path, config).await?;
        Ok(())
    }

    /// Get the server URL
    pub fn url(&self) -> String {
        format!("http://127.0.0.1:{port}", port = self.port)
    }
}

impl Drop for ReferenceServerManager {
    fn drop(&mut self) {
        if let Some(mut process) = self.process.take() {
            let _ = process.start_kill();
        }
    }
}
