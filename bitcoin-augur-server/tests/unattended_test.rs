//! What a server that nobody watches does when its node or its disk fails.

use axum::http::{Request, StatusCode};
use bitcoin_augur::{FeeEstimator, MempoolSnapshot};
use bitcoin_augur_server::bitcoin::{BitcoinClient, BitcoinRpcClient, BitcoinRpcConfig, RpcAuth};
use bitcoin_augur_server::persistence::SnapshotStore;
use bitcoin_augur_server::server::{create_app, run_server, MAX_CONNECTIONS};
use bitcoin_augur_server::service::MempoolCollector;
use jiff::Timestamp;
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::Duration;
use tempfile::TempDir;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::time::Instant;
use tower::ServiceExt;
use wiremock::{matchers::any, Mock, MockServer, ResponseTemplate};

#[path = "common/node.rs"]
mod node;

struct Server {
    collector: Arc<MempoolCollector>,
    node: MockServer,
    data: TempDir,
}

impl Server {
    async fn new(interval: Duration) -> anyhow::Result<Self> {
        let node = MockServer::start().await;
        let data = TempDir::new()?;
        let client = BitcoinRpcClient::new(BitcoinRpcConfig {
            url: node.uri(),
            auth: RpcAuth::Password {
                username: "rpcuser".to_string(),
                password: "hunter2".to_string(),
            },
            connect_timeout: Duration::from_millis(300),
            timeout: Duration::from_millis(300),
        })?;
        let collector = Arc::new(MempoolCollector::new(
            BitcoinClient::Real(client),
            SnapshotStore::new(data.path())?,
            FeeEstimator::new(),
            interval,
        ));
        Ok(Self {
            collector,
            node,
            data,
        })
    }

    async fn collect(&self, node_says: &NodeSays) {
        self.node.reset().await;
        let node_says = node_says.clone();
        let mock = Mock::given(any()).respond_with(move |request: &_| node_says(request));
        mock.mount(&self.node).await;
        self.collector.collect().await;
    }

    /// Answers of the API hold nothing about the node or the disk.
    async fn get(&self, path: &str) -> anyhow::Result<(StatusCode, Value)> {
        let request = Request::builder()
            .uri(path)
            .body(axum::body::Body::empty())?;
        let response = create_app(self.collector.clone()).oneshot(request).await?;
        let status = response.status();
        let body = axum::body::to_bytes(response.into_body(), 100_000).await?;
        let text = String::from_utf8(body.to_vec())?;
        let port = self.node.address().port().to_string();
        let data = self.data.path().to_str().unwrap();
        for private in ["127.0.0.1", "localhost", &port, "rpcuser", "hunter2", data] {
            assert!(!text.contains(private), "{private} in {text}");
        }
        Ok((status, serde_json::from_str(&text).unwrap_or(json!(text))))
    }
}

type NodeSays = Arc<dyn Fn(&wiremock::Request) -> ResponseTemplate + Send + Sync>;

fn mempool(entries: Value) -> NodeSays {
    mempool_on("main", entries)
}

fn mempool_on(chain: &str, entries: Value) -> NodeSays {
    let chain = json!({"chain": chain, "blocks": 850_000, "initialblockdownload": false});
    Arc::new(move |request| node::answer(request, &chain, true, &entries))
}

async fn wait(duration: Duration) {
    tokio::time::pause();
    tokio::time::advance(duration).await;
    tokio::time::resume();
}

#[tokio::test]
async fn health_and_fees_tell_when_collections_fail() -> anyhow::Result<()> {
    let good = mempool(json!({"a": {"weight": 400, "fees": {"base": 0.00001}}}));
    let silent: NodeSays =
        Arc::new(|_| ResponseTemplate::new(200).set_delay(Duration::from_secs(60)));
    let refusal: NodeSays = Arc::new(|_| ResponseTemplate::new(401));
    // Three intervals, but never less than 90 seconds
    for (interval, limit) in [(1, 90), (40, 120)] {
        let server = Server::new(Duration::from_secs(interval)).await?;
        let (status, body) = server.get("/health").await?;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(body["message"], "No mempool collection has succeeded yet");
        for path in ["/fees", "/fees/target/6"] {
            let (status, body) = server.get(path).await?;
            assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
            assert_eq!(body["message"], "No fee estimates available yet");
        }

        for (bad, reason) in [
            (silent.clone(), "in time"),
            (refusal.clone(), "refused the credentials"),
            (mempool(json!({"new": {}})), "entries that can't be read"),
            (mempool_on("signet", json!({})), "on another network"),
        ] {
            server.collect(&good).await;
            assert_eq!(server.get("/health").await?, (StatusCode::OK, json!("OK")));
            let (_, fresh) = server.get("/fees").await?;
            assert_eq!(fresh.get("stale"), None);
            assert_eq!(server.get("/fees/target/6").await?.1.get("stale"), None);

            wait(Duration::from_secs(limit - 2)).await;
            server.collect(&bad).await;
            assert_eq!(server.get("/health").await?.0, StatusCode::OK);

            wait(Duration::from_secs(2)).await;
            let (status, body) = server.get("/health").await?;
            assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
            let message = body["message"].as_str().unwrap();
            assert!(message.contains(reason), "{message}");
            assert!(
                message.contains(&format!(" {limit} seconds ago")),
                "{message}"
            );

            let (status, mut stale) = server.get("/fees").await?;
            assert_eq!(status, StatusCode::OK);
            assert_eq!(stale["stale"].take(), true);
            assert_eq!(stale["mempool_update_time"], fresh["mempool_update_time"]);
            // Also when the node is on another one now
            assert_eq!(stale["network"], "main");
            assert_eq!(server.get("/fees/target/6").await?.1["stale"], true);
        }
    }
    Ok(())
}

/// Serves on a free port and returns it.
async fn listen(app: axum::Router) -> anyhow::Result<u16> {
    let port = std::net::TcpListener::bind("127.0.0.1:0")?
        .local_addr()?
        .port();
    tokio::spawn(run_server(app, "127.0.0.1", port, std::future::pending()));
    while TcpStream::connect(("127.0.0.1", port)).await.is_err() {
        tokio::task::yield_now().await;
    }
    Ok(port)
}

/// A client that asks and never reads the answers must not keep its connection.
#[tokio::test(start_paused = true)]
async fn clients_that_never_read_are_closed() -> anyhow::Result<()> {
    let server = Server::new(Duration::from_secs(30)).await?;
    let port = listen(create_app(server.collector.clone())).await?;
    let mut client = TcpStream::connect(("127.0.0.1", port)).await?;
    let requests = b"GET /health HTTP/1.1\r\nHost: a\r\n\r\n".repeat(1000);
    let closed = async { while client.write_all(&requests).await.is_ok() {} };
    tokio::time::timeout(Duration::from_secs(100), closed).await?;
    Ok(())
}

#[tokio::test(start_paused = true)]
async fn no_connection_is_open_for_more_than_a_minute() -> anyhow::Result<()> {
    let never = || std::future::pending::<()>();
    let port = listen(axum::Router::new().route("/", axum::routing::get(never))).await?;
    let start = Instant::now();
    let mut client = TcpStream::connect(("127.0.0.1", port)).await?;
    client
        .write_all(b"GET / HTTP/1.1\r\nHost: a\r\n\r\n")
        .await?;
    let mut answer = Vec::new();
    let closed = client.read_to_end(&mut answer);
    tokio::time::timeout(Duration::from_secs(100), closed).await??;
    assert_eq!((start.elapsed().as_secs(), answer.len()), (60, 0));
    Ok(())
}

/// Clients that vanish or mean harm must not use up the open files of the process.
#[tokio::test(start_paused = true)]
async fn silent_clients_are_limited_and_closed() -> anyhow::Result<()> {
    let server = Server::new(Duration::from_secs(30)).await?;
    let port = listen(create_app(server.collector.clone())).await?;
    let connect = || TcpStream::connect(("127.0.0.1", port));

    let start = Instant::now();
    let mut silent = Vec::new();
    for i in 0..MAX_CONNECTIONS {
        let mut client = connect().await?;
        if i % 2 == 0 {
            client.write_all(b"GET /health HTTP/1.1\r\n").await?;
        }
        silent.push(client);
    }
    let mut late = connect().await?;
    late.write_all(b"GET /health HTTP/1.0\r\n\r\n").await?;
    let mut answer = String::new();
    late.read_to_string(&mut answer).await?;
    assert!(answer.starts_with("HTTP/1.0 503 "), "{answer}");
    // It waited until the server closed a silent one. The clock of the test jumps ahead.
    assert!(start.elapsed() >= Duration::from_secs(30));
    for mut client in silent {
        let mut rest = Vec::new();
        let closed = client.read_to_end(&mut rest);
        tokio::time::timeout(Duration::from_secs(1), closed).await??;
    }
    Ok(())
}

/// The inflow is what came between two snapshots, divided by the time between them.
#[tokio::test]
async fn a_snapshot_has_the_time_of_its_listing() -> anyhow::Result<()> {
    let server = Server::new(Duration::from_secs(30)).await?;
    let good = mempool(json!({"a": {"weight": 400, "fees": {"base": 0.00001}}}));
    let slow_details: NodeSays = Arc::new(move |request| {
        let details = String::from_utf8_lossy(&request.body).contains("getmempoolentry");
        good(request).set_delay(Duration::from_millis(if details { 200 } else { 0 }))
    });
    server.collect(&slow_details).await;
    let (_, fees) = server.get("/fees").await?;
    let time: Timestamp = fees["mempool_update_time"].as_str().unwrap().parse()?;
    assert!(Timestamp::now().as_millisecond() - time.as_millisecond() >= 200);
    Ok(())
}

#[tokio::test]
async fn requests_and_collections_do_not_need_the_disk() -> anyhow::Result<()> {
    let server = Server::new(Duration::from_secs(30)).await?;
    let store = SnapshotStore::new(server.data.path())?;
    for minutes in [20, 10] {
        let time = Timestamp::now() - Duration::from_secs(60 * minutes);
        store.save_snapshot(&MempoolSnapshot::new(
            850_000,
            time,
            [(200, 9_000_000)].into(),
        ))?;
    }
    server.collector.load_history(true).await?;
    let (_, loaded) = server.get("/fees/target/6").await?;
    assert_eq!(
        loaded["estimates"]["6"]["probabilities"]
            .as_object()
            .unwrap()
            .len(),
        5
    );

    // No directory can be made below a file.
    std::fs::remove_dir_all(server.data.path())?;
    std::fs::write(server.data.path(), "")?;
    assert_eq!(server.get("/fees/target/6").await?.1, loaded);
    server
        .collect(&mempool(
            json!({"a": {"weight": 400, "fees": {"base": 0.1}}}),
        ))
        .await;
    assert_eq!(server.get("/health").await?.0, StatusCode::OK);
    let (_, collected) = server.get("/fees").await?;
    assert_eq!(collected["estimates"].as_object().unwrap().len(), 11);
    let lowest = &collected["estimates"]["144"]["probabilities"]["0.05"];
    assert_eq!(lowest["fee_rate"], 2.345, "what the node accepts");
    std::fs::remove_file(server.data.path())?;
    Ok(())
}
