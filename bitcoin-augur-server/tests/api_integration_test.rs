//! The HTTP API must serve what Block's Augur 0.3.3 answers for the same snapshots.

#[path = "../../bitcoin-augur/tests/reference/scenarios.rs"]
mod scenarios;

use axum::http::StatusCode;
use bitcoin_augur::{FeeEstimator, MempoolSnapshot};
use bitcoin_augur_server::bitcoin::{BitcoinClient, MockBitcoinClient};
use bitcoin_augur_server::persistence::SnapshotStore;
use bitcoin_augur_server::server::create_app;
use bitcoin_augur_server::service::MempoolCollector;
use jiff::Timestamp;
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::Duration;
use tempfile::TempDir;
use tower::ServiceExt;

const ANSWERS: &str = include_str!("../../bitcoin-augur/tests/reference/answers-0.3.3.tsv");

/// The recorded answers in the format of the API. Targets without any quote are left out.
fn recorded(floor: &str, id: &str) -> Value {
    let mut estimates = json!({});
    for line in ANSWERS.lines() {
        let fields: Vec<&str> = line.split('\t').collect();
        if fields[..2] != [floor, id] {
            continue;
        }
        let quotes = ["0.05", "0.20", "0.50", "0.80", "0.95"]
            .iter()
            .zip(&fields[3..]);
        for (probability, fee) in quotes {
            if let Ok(fee) = fee.parse::<f64>() {
                estimates[fields[2]]["probabilities"][probability]["fee_rate"] =
                    json!((fee * 1e4).round() / 1e4);
            }
        }
    }
    estimates
}

struct Server {
    app: axum::Router,
    target: Option<f64>,
    _data: TempDir,
}

impl Server {
    /// A server that finds a recorded history on disk, ending `seconds_ago`.
    async fn new(id: &str, floor: f64, seconds_ago: i64) -> anyhow::Result<Self> {
        let data = TempDir::new()?;
        let store = SnapshotStore::new(data.path())?;
        let scenario = scenarios::all().into_iter().find(|s| s.id == id).unwrap();
        let end = Timestamp::now().as_millisecond() / 1000 * 1000 - seconds_ago * 1000;
        let shift = end - scenario.snapshots.last().unwrap().time_ms;
        for snapshot in &scenario.snapshots {
            let mut snapshot = snapshot.clone();
            snapshot.time_ms += shift;
            store.save_snapshot(&snapshot.to_mempool_snapshot())?;
        }
        if seconds_ago > 0 {
            store.save_snapshot(&MempoolSnapshot::empty(900_000, Timestamp::now()))?;
        }
        let collector = Arc::new(MempoolCollector::new(
            BitcoinClient::Mock(MockBitcoinClient::new()),
            store,
            FeeEstimator::new().with_min_fee_rate(floor)?,
            Duration::from_secs(30),
        ));
        collector.load_history(true).await?;
        Ok(Self {
            app: create_app(collector),
            target: scenario.target,
            _data: data,
        })
    }

    async fn get(&self, path: &str) -> anyhow::Result<(StatusCode, Value)> {
        let request = axum::http::Request::builder()
            .uri(path)
            .body(axum::body::Body::empty())?;
        let response = self.app.clone().oneshot(request).await?;
        let status = response.status();
        let body = axum::body::to_bytes(response.into_body(), 100_000).await?;
        Ok((status, serde_json::from_slice(&body).unwrap_or_default()))
    }
}

#[tokio::test]
async fn fees_are_the_recorded_answers() -> anyhow::Result<()> {
    for (id, floor, name) in [("congested-0", 1.0, "1.0"), ("subsat-0", 0.1, "0.1")] {
        let expected = recorded(name, id);
        assert_eq!(expected.as_object().unwrap().len(), 11);
        let (status, body) = Server::new(id, floor, 0).await?.get("/fees").await?;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["estimates"], expected, "{id}");
        assert!(body["mempool_update_time"].is_string());
    }
    Ok(())
}

#[tokio::test]
async fn fees_for_a_target_are_the_recorded_answers() -> anyhow::Result<()> {
    let server = Server::new("congested-3", 1.0, 0).await?;
    let target = server.target.unwrap();
    let (status, body) = server.get(&format!("/fees/target/{target}")).await?;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["estimates"], recorded("1.0", "congested-3"));

    for refused in ["144.5", "145", "400", "2.9", "0", "-1", "NaN", "inf"] {
        let (status, body) = server.get(&format!("/fees/target/{refused}")).await?;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{refused}");
        let message = body["message"].as_str().unwrap();
        assert!(message.contains("between 3 and 144"), "{message}");
    }
    Ok(())
}

#[tokio::test]
async fn historical_fees_are_the_recorded_answers() -> anyhow::Result<()> {
    let hours = 5 * 3600;
    let server = Server::new("congested-0", 1.0, hours).await?;
    let time = Timestamp::now().as_second() - hours;
    let (status, body) = server
        .get(&format!("/historical_fee?timestamp={time}"))
        .await?;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["estimates"], recorded("1.0", "congested-0"));
    Ok(())
}

#[tokio::test]
async fn no_fee_is_quoted_from_a_single_snapshot() -> anyhow::Result<()> {
    let server = Server::new("single-0", 1.0, 0).await?;
    for path in ["/fees", "/fees/target/6"] {
        let (status, body) = server.get(path).await?;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["estimates"], json!({}));
    }
    Ok(())
}

#[tokio::test]
async fn historical_fees_need_a_time_with_data() -> anyhow::Result<()> {
    let server = Server::new("busy-0", 1.0, 0).await?;
    let now = Timestamp::now().as_second();
    for (query, expected) in [
        (String::new(), StatusCode::BAD_REQUEST),
        (format!("?timestamp={}", i64::MAX), StatusCode::BAD_REQUEST),
        (
            format!("?timestamp={}", now + 3600),
            StatusCode::BAD_REQUEST,
        ),
        (
            format!("?timestamp={}", now - 400 * 86400),
            StatusCode::BAD_REQUEST,
        ),
        (
            format!("?timestamp={}", now - 30 * 86400),
            StatusCode::NOT_FOUND,
        ),
    ] {
        let (status, _) = server.get(&format!("/historical_fee{query}")).await?;
        assert_eq!(status, expected, "{query}");
    }
    Ok(())
}
