//! The server program itself, from its flags to its answers and its end.

mod common;

use bitcoin_augur_server::persistence::SnapshotStore;
use jiff::Timestamp;
use serde_json::Value;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};
use tempfile::TempDir;

struct Server {
    process: Child,
    port: u16,
    data: TempDir,
}

impl Server {
    fn start(data: TempDir, flags: &[&str], env: &[(&str, &str)]) -> anyhow::Result<Self> {
        let port = TcpListener::bind("127.0.0.1:0")?.local_addr()?.port();
        let process = Command::new(env!("CARGO_BIN_EXE_bitcoin-augur-server"))
            .current_dir(data.path())
            .env("HOME", data.path())
            .envs(env.iter().copied())
            .args(["--host", "127.0.0.1", "--port", &port.to_string()])
            .args(flags)
            .stderr(Stdio::null())
            .spawn()?;
        Ok(Self {
            process,
            port,
            data,
        })
    }

    fn connect(&self) -> anyhow::Result<TcpStream> {
        within_ten_seconds(|| Ok(TcpStream::connect(("127.0.0.1", self.port)).ok()))
    }

    /// Whether `--health-check` ends with 0, and what it says. The host is the default, `0.0.0.0`.
    fn health_check(&self) -> anyhow::Result<(bool, String)> {
        let result = Command::new(env!("CARGO_BIN_EXE_bitcoin-augur-server"))
            .current_dir(self.data.path())
            .env("AUGUR_SERVER_PORT", self.port.to_string())
            // Not its business, though a server would not start with it
            .env("AUGUR_BITCOIN_RPC_URL", "http://192.0.2.10:8332")
            .arg("--health-check")
            .output()?;
        let said = String::from_utf8(result.stderr)?;
        Ok((result.status.success(), said))
    }

    /// The status line and the body as JSON
    fn get(&self, path: &str) -> anyhow::Result<(String, Value)> {
        let mut client = self.connect()?;
        write!(client, "GET {path} HTTP/1.0\r\n\r\n")?;
        let mut answer = String::new();
        client.read_to_string(&mut answer)?;
        let (head, body) = answer.split_once("\r\n\r\n").unwrap_or_default();
        let status = head.lines().next().unwrap_or_default().to_string();
        Ok((status, serde_json::from_str(body).unwrap_or_default()))
    }
}

/// Stops the server when a test ends, also when it fails.
impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
    }
}

fn within_ten_seconds<T>(
    mut attempt: impl FnMut() -> anyhow::Result<Option<T>>,
) -> anyhow::Result<T> {
    let start = Instant::now();
    loop {
        if let Some(result) = attempt()? {
            return Ok(result);
        }
        anyhow::ensure!(start.elapsed() < Duration::from_secs(10), "too slow");
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn stored_fees_are_served_until_the_node_answers() -> anyhow::Result<()> {
    let node = TcpListener::bind("127.0.0.1:0")?;
    let url = format!("http://{}", node.local_addr()?);
    let data = TempDir::new()?;
    let now = Timestamp::now().as_second();
    common::store_history(
        &SnapshotStore::new(data.path().join("kept"))?,
        "subsat-0",
        now,
    )?;
    let flags = ["--init-from-store", "--min-fee-rate=0.1", "--data-dir=kept"];
    let env = [
        ("AUGUR_BITCOIN_RPC_USERNAME", "u"),
        ("AUGUR_BITCOIN_RPC_URL", &url),
    ];
    let server = Server::start(data, &flags, &env)?;
    let (status, body) = server.get("/fees")?;
    assert_eq!(status, "HTTP/1.0 200 OK");
    assert_eq!(body["estimates"], common::recorded("0.1", "subsat-0"));
    assert_eq!(body["stale"], true);
    assert_eq!(body.get("network"), None);
    assert_eq!(server.get("/health")?.0, "HTTP/1.0 503 Service Unavailable");
    let (healthy, said) = server.health_check()?;
    assert!(!healthy);
    assert!(said.contains("No mempool collection has succeeded yet"));
    Ok(())
}

#[test]
fn test_mode_quotes_after_two_collections() -> anyhow::Result<()> {
    let flags = ["--test-mode", "--interval-secs=1"];
    let mut server = Server::start(TempDir::new()?, &flags, &[])?;
    let body = within_ten_seconds(|| {
        let (_, body) = server.get("/fees")?;
        let quoted = body["estimates"]["6"].is_object();
        Ok(quoted.then_some(body))
    })?;
    assert_eq!(body["estimates"].as_object().unwrap().len(), 11);
    assert_eq!(body["network"], "test mode");
    assert_eq!(server.get("/health")?.0, "HTTP/1.0 200 OK");
    let store = SnapshotStore::new(server.data.path().join("mempool_data_test"))?;
    let now = Timestamp::now();
    let snapshots = store.get_snapshots(now - Duration::from_secs(60), now)?;
    assert!(snapshots.len() >= 2);
    for snapshot in snapshots {
        assert_eq!(snapshot.block_height, 850_000);
        let weights = [(139, 2000), (208, 2000), (248, 2000)].into();
        assert_eq!(snapshot.bucketed_weights, weights);
    }
    assert_eq!(server.health_check()?, (true, String::new()));
    server.process.kill()?;
    server.process.wait()?;
    assert!(!server.health_check()?.0);
    Ok(())
}

#[test]
fn sigterm_stops_the_server() -> anyhow::Result<()> {
    stops_while_the_node_and_a_client_are_silent("TERM")
}

#[test]
fn sigint_stops_the_server() -> anyhow::Result<()> {
    stops_while_the_node_and_a_client_are_silent("INT")
}

fn stops_while_the_node_and_a_client_are_silent(signal: &str) -> anyhow::Result<()> {
    let node = TcpListener::bind("127.0.0.1:0")?;
    node.set_nonblocking(true)?;
    let url = format!("http://{}", node.local_addr()?);
    let env = [
        ("AUGUR_BITCOIN_RPC_USERNAME", "u"),
        ("AUGUR_BITCOIN_RPC_URL", &url),
        // The login must never go to a proxy, so the call below comes to the node all the same.
        ("http_proxy", "http://127.0.0.1:9"),
    ];
    let mut server = Server::start(TempDir::new()?, &[], &env)?;

    // The node takes the call and never answers it.
    let (mut call, _) = within_ten_seconds(|| Ok(node.accept().ok()))?;
    call.set_nonblocking(false)?;
    assert!(call.read(&mut [0; 100])? > 0);
    // This client never finishes its request.
    let mut client = server.connect()?;
    client.write_all(b"GET /health HTTP/1.1\r\n")?;

    let id = server.process.id().to_string();
    let sent = Command::new("kill").args(["-s", signal, &id]).status()?;
    assert!(sent.success());
    let status = within_ten_seconds(|| Ok(server.process.try_wait()?))?;
    assert_eq!(status.code(), Some(0));
    Ok(())
}
