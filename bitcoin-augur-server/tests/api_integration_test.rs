//! The HTTP API must serve what Block's Augur 0.3.3 answers for the same snapshots.

mod common;

use axum::http::StatusCode;
use bitcoin_augur::{FeeEstimator, MempoolSnapshot};
use bitcoin_augur_server::bitcoin::BitcoinClient;
use bitcoin_augur_server::persistence::SnapshotStore;
use bitcoin_augur_server::server::create_app;
use bitcoin_augur_server::service::MempoolCollector;
use common::{recorded, store_history};
use jiff::Timestamp;
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::Duration;
use tempfile::TempDir;
use tower::ServiceExt;

const HOUR: i64 = 60 * 60;
const DAY: i64 = 24 * HOUR;

fn now() -> i64 {
    Timestamp::now().as_second()
}

struct Server {
    app: axum::Router,
    target: Option<f64>,
    store: SnapshotStore,
    _data: TempDir,
}

impl Server {
    /// A server that finds a recorded history on disk, ending at `end`.
    async fn new(id: &str, floor: f64, end: i64) -> anyhow::Result<Self> {
        let data = TempDir::new()?;
        let store = SnapshotStore::new(data.path())?;
        let target = store_history(&store, id, end)?;
        store.chain("signet")?;
        let collector = Arc::new(MempoolCollector::new(
            BitcoinClient::Mock,
            SnapshotStore::new(data.path())?,
            FeeEstimator::new().with_min_fee_rate(floor)?,
            Duration::from_secs(30),
        ));
        collector.load_history(true).await?;
        Ok(Self {
            app: create_app(collector),
            target,
            store,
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
        let (status, body) = Server::new(id, floor, now()).await?.get("/fees").await?;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["estimates"], expected, "{id}");
        assert!(body["mempool_update_time"].is_string());
        assert_eq!(body["network"], "signet");
    }
    Ok(())
}

#[tokio::test]
async fn fees_for_a_target_are_the_recorded_answers() -> anyhow::Result<()> {
    let server = Server::new("congested-3", 1.0, now()).await?;
    let target = server.target.unwrap();
    let (status, body) = server.get(&format!("/fees/target/{target}")).await?;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["estimates"], recorded("1.0", "congested-3"));
    assert_eq!(body["network"], "signet");

    for accepted in ["3", "4", "144"] {
        let (status, body) = server.get(&format!("/fees/target/{accepted}")).await?;
        assert_eq!(status, StatusCode::OK);
        assert!(body["estimates"][accepted].is_object(), "{body}");
    }
    let whole = server.get("/fees/target/4").await?;
    assert_eq!(server.get("/fees/target/4.9").await?, whole);
    let (status, _) = server.get("/fees/target/six").await?;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    for refused in ["144.5", "145", "400", "2.9", "0", "-1", "NaN", "inf"] {
        let (status, body) = server.get(&format!("/fees/target/{refused}")).await?;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{refused}");
        let message = body["message"].as_str().unwrap();
        assert!(message.contains("between 3 and 144"), "{message}");
    }
    Ok(())
}

#[tokio::test]
async fn no_fee_is_quoted_from_a_single_snapshot() -> anyhow::Result<()> {
    let server = Server::new("single-0", 1.0, now()).await?;
    for path in ["/fees", "/fees/target/6"] {
        let (status, body) = server.get(path).await?;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["estimates"], json!({}));
    }
    Ok(())
}

#[tokio::test]
async fn past_fees_come_from_the_day_before_the_requested_time() -> anyhow::Result<()> {
    let end = now() - 3 * DAY;
    let server = Server::new("congested-0", 1.0, end).await?;
    // One snapshot just before that day and one just after the requested time, both from a very
    // different mempool. Either would change the fees.
    for time in [end - DAY - 1, end + 2] {
        let buckets = [(900, 4_000_000_000)].into();
        let snapshot = MempoolSnapshot::new(900_000, Timestamp::from_second(time)?, buckets);
        server.store.save_snapshot(&snapshot)?;
    }
    for time in [end, end + 1] {
        let (status, body) = server
            .get(&format!("/historical_fee?timestamp={time}"))
            .await?;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["estimates"], recorded("1.0", "congested-0"));
        let shown = format!("{:.3}", Timestamp::from_second(end)?);
        assert_eq!(body["mempool_update_time"], shown);
        assert_eq!(body["network"], "signet");
        assert_eq!(body.get("stale"), None);
    }
    // The last snapshot is from `end + 2`. `/fees` marks fees that are 90 seconds old.
    for (time, stale) in [(end + 91, json!(null)), (end + 92, json!(true))] {
        let path = format!("/historical_fee?timestamp={time}");
        let (status, body) = server.get(&path).await?;
        assert_eq!((status, &body["stale"]), (StatusCode::OK, &stale), "{time}");
    }
    Ok(())
}

#[tokio::test]
async fn past_fees_need_a_time_with_data_in_the_last_year() -> anyhow::Result<()> {
    let server = Server::new("busy-0", 1.0, now()).await?;
    let (bad, missing) = (StatusCode::BAD_REQUEST, StatusCode::NOT_FOUND);
    for (time, expected, message) in [
        (now(), StatusCode::OK, None),
        (now() + 60, bad, Some("future")),
        (i64::MAX, bad, Some("future")),
        (now() - 20 * DAY, missing, Some("No historical data")),
        (now() - 365 * DAY + 60, missing, Some("No historical data")),
        (now() - 365 * DAY - 1, bad, Some("too far in the past")),
        (i64::MIN, bad, Some("too far in the past")),
    ] {
        let (status, body) = server
            .get(&format!("/historical_fee?timestamp={time}"))
            .await?;
        assert_eq!(status, expected, "{time}");
        if let Some(message) = message {
            assert!(
                body["message"].as_str().unwrap().contains(message),
                "{body}"
            );
        }
    }
    for query in ["", "?timestamp=", "?timestamp=noon", "?timestamp=1.5"] {
        let (status, _) = server.get(&format!("/historical_fee{query}")).await?;
        assert_eq!(status, bad, "{query}");
    }
    Ok(())
}
