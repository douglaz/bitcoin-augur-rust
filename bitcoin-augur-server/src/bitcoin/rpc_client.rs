use super::Mempool;
use bitcoin_augur::MempoolTransaction;
use reqwest::{redirect::Policy, Client, StatusCode};
use serde::Deserialize;
use serde_json::{json, value::RawValue};
use std::collections::HashMap;
use std::fmt;
use std::path::PathBuf;
use std::time::Duration;
use thiserror::Error;
use tracing::{debug, info};

/// Bitcoin RPC configuration
#[derive(Debug, Clone)]
pub struct BitcoinRpcConfig {
    pub url: String,
    pub auth: RpcAuth,
    /// Limit for establishing the connection
    pub connect_timeout: Duration,
    /// Limit for the whole request, until the last byte of the answer
    pub timeout: Duration,
}

/// How to log in to Bitcoin Core
#[derive(Clone, PartialEq)]
pub enum RpcAuth {
    Password {
        username: String,
        password: String,
    },
    /// Read before every request, because Bitcoin Core writes a new one at every start.
    CookieFile(PathBuf),
}

impl fmt::Debug for RpcAuth {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Password { username, .. } => f
                .debug_struct("Password")
                .field("username", username)
                .field("password", &"[redacted]")
                .finish(),
            Self::CookieFile(path) => f.debug_tuple("CookieFile").field(path).finish(),
        }
    }
}

/// Bitcoin RPC error types. Their text is for the log only: it may hold addresses and paths.
#[derive(Error, Debug)]
pub enum RpcError {
    #[error("HTTP request failed")]
    HttpError(#[from] reqwest::Error),

    #[error("Failed to read the cookie file {path}", path = .path.display())]
    CookieFile {
        path: PathBuf,
        source: std::io::Error,
    },

    #[error("HTTP status {0}")]
    Status(StatusCode),

    #[error("Failed to parse the answer")]
    JsonError(#[from] serde_json::Error),

    #[error("RPC error {code}: {message}")]
    #[allow(clippy::enum_variant_names)]
    RpcError { code: i32, message: String },

    #[error("Invalid response: no result for {0}")]
    MissingResult(&'static str),

    #[error("The node is still syncing the block chain")]
    Syncing,

    #[error("The node is still loading its saved mempool")]
    LoadingMempool,

    #[error("{unreadable} of {total} mempool entries can't be read")]
    UnreadableEntries { unreadable: usize, total: usize },
}

impl RpcError {
    /// What went wrong, without anything private.
    pub fn public_reason(&self) -> &'static str {
        match self {
            Self::HttpError(e) if e.is_timeout() => "the Bitcoin node did not answer in time",
            Self::HttpError(_) => "the Bitcoin node can't be reached",
            Self::CookieFile { .. } => "the credentials for the Bitcoin node can't be read",
            Self::Status(StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN) => {
                "the Bitcoin node refused the credentials"
            }
            Self::Status(_) | Self::RpcError { .. } => "the Bitcoin node answered with an error",
            Self::JsonError(_) | Self::MissingResult(_) => {
                "the Bitcoin node gave an answer that can't be read"
            }
            Self::Syncing => "the Bitcoin node is still syncing",
            Self::LoadingMempool => "the Bitcoin node is still loading its mempool",
            Self::UnreadableEntries { .. } => "the mempool has entries that can't be read",
        }
    }
}

/// Bitcoin RPC client for fetching mempool data
pub struct BitcoinRpcClient {
    client: Client,
    config: BitcoinRpcConfig,
}

/// The parts of an answer stay text until their type is known. A whole mempool as a tree of
/// JSON values would take gigabytes.
#[derive(Deserialize)]
struct RpcResponse<'a> {
    #[serde(borrow)]
    result: Option<&'a RawValue>,
    error: Option<RpcErrorResponse>,
    #[serde(borrow)]
    id: &'a RawValue,
}

#[derive(Deserialize)]
struct RpcErrorResponse {
    code: i32,
    message: String,
}

#[derive(Deserialize)]
struct BlockchainInfo {
    chain: String,
    blocks: u32,
    initialblockdownload: bool,
}

#[derive(Deserialize)]
struct MempoolInfo {
    loaded: bool,
}

#[derive(Deserialize)]
struct MempoolEntry {
    vsize: Option<u64>,
    weight: Option<u64>,
    fees: MempoolFees,
}

#[derive(Deserialize)]
struct MempoolFees {
    base: f64,
}

impl MempoolEntry {
    /// `None` unless the entry has a weight and a fee.
    fn transaction(&self) -> Option<MempoolTransaction> {
        // Use weight if available, otherwise calculate from vsize
        let weight = self.weight.or_else(|| self.vsize?.checked_mul(4))?;
        // Convert BTC to satoshis. The product is often just below the whole number.
        let fee_sats = (self.fees.base * 100_000_000.0).round();
        (weight > 0 && fee_sats >= 0.0).then(|| MempoolTransaction::new(weight, fee_sats as u64))
    }
}

impl BitcoinRpcClient {
    /// Creates a new Bitcoin RPC client
    pub fn new(config: BitcoinRpcConfig) -> Result<Self, RpcError> {
        let client = Client::builder()
            // Proxy settings in the environment would send the login to the proxy.
            .no_proxy()
            // A node never redirects, and the login could follow to an address without TLS.
            .redirect(Policy::none())
            .connect_timeout(config.connect_timeout)
            .timeout(config.timeout)
            .build()?;
        Ok(Self { client, config })
    }

    async fn credentials(&self) -> Result<(String, String), RpcError> {
        match &self.config.auth {
            RpcAuth::Password { username, password } => Ok((username.clone(), password.clone())),
            RpcAuth::CookieFile(path) => tokio::fs::read_to_string(path)
                .await
                .and_then(|cookie| {
                    let (username, password) = cookie.trim().split_once(':').ok_or_else(|| {
                        std::io::Error::other("the format is not username:password")
                    })?;
                    Ok((username.to_string(), password.to_string()))
                })
                .map_err(|source| RpcError::CookieFile {
                    path: path.clone(),
                    source,
                }),
        }
    }

    /// Gets the network, the current block height and all mempool transactions
    pub async fn get_mempool(&self) -> Result<Mempool, RpcError> {
        debug!("Fetching blockchain height and mempool data");

        let (username, password) = self.credentials().await?;
        let response = self
            .client
            .post(&self.config.url)
            .basic_auth(username, Some(password))
            .json(&json!([
                {"jsonrpc": "1.0", "id": "height", "method": "getblockchaininfo", "params": []},
                // Before the listing: a mempool that is loaded now is complete in the next answer.
                {"jsonrpc": "1.0", "id": "info", "method": "getmempoolinfo", "params": []},
                // true asks for the details of every transaction
                {"jsonrpc": "1.0", "id": "mempool", "method": "getrawmempool", "params": [true]},
            ]))
            .send()
            .await?;
        if !response.status().is_success() {
            return Err(RpcError::Status(response.status()));
        }
        let body = response.bytes().await?;

        // A full mempool takes seconds to parse, which would hold up HTTP requests.
        let parsed = tokio::task::spawn_blocking(move || parse_mempool(&body)).await;
        let mempool = parsed.map_err(|_| RpcError::MissingResult("mempool"))??;
        info!(
            "Fetched {count} mempool transactions at height {height}",
            count = mempool.transactions.len(),
            height = mempool.height
        );
        Ok(mempool)
    }
}

fn parse_mempool(body: &[u8]) -> Result<Mempool, RpcError> {
    let mut responses: Vec<RpcResponse> = serde_json::from_slice(body)?;
    let mut result = |id: &'static str| {
        let position = responses
            .iter()
            .position(|response| response.id.get().trim_matches('"') == id)
            .ok_or(RpcError::MissingResult(id))?;
        let response = responses.swap_remove(position);
        match response.error {
            Some(RpcErrorResponse { code, message }) => Err(RpcError::RpcError { code, message }),
            None => response.result.ok_or(RpcError::MissingResult(id)),
        }
    };

    // The mempool is nearly empty in both states, so the fees would look right and be too low.
    let info: BlockchainInfo = serde_json::from_str(result("height")?.get())?;
    if info.initialblockdownload {
        return Err(RpcError::Syncing);
    }
    let mempool: MempoolInfo = serde_json::from_str(result("info")?.get())?;
    if !mempool.loaded {
        return Err(RpcError::LoadingMempool);
    }
    let entries: HashMap<String, &RawValue> = serde_json::from_str(result("mempool")?.get())?;

    let transactions: Vec<_> = entries
        .values()
        .filter_map(|entry| serde_json::from_str::<MempoolEntry>(entry.get()).ok())
        .filter_map(|entry| entry.transaction())
        .collect();
    // Fees from a part of the mempool would look right and be too low.
    match entries.len() - transactions.len() {
        0 => Ok(Mempool {
            chain: info.chain,
            height: info.blocks,
            transactions,
        }),
        unreadable => Err(RpcError::UnreadableEntries {
            unreadable,
            total: entries.len(),
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use serde_json::Value;
    use wiremock::matchers::{body_partial_json, header, method};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    fn client(url: String, auth: RpcAuth) -> BitcoinRpcClient {
        BitcoinRpcClient::new(BitcoinRpcConfig {
            url,
            auth,
            connect_timeout: Duration::from_secs(5),
            timeout: Duration::from_millis(500),
        })
        .unwrap()
    }

    fn password() -> RpcAuth {
        RpcAuth::Password {
            username: "test".to_string(),
            password: "pass".to_string(),
        }
    }

    fn answer(mempool: Value) -> ResponseTemplate {
        answer_while(false, true, mempool)
    }

    fn answer_while(syncing: bool, loaded: bool, mempool: Value) -> ResponseTemplate {
        let chain = json!({"chain": "main", "blocks": 850_000, "initialblockdownload": syncing});
        ResponseTemplate::new(200).set_body_json(json!([
            {"result": chain, "error": null, "id": "height"},
            {"result": {"loaded": loaded}, "error": null, "id": "info"},
            {"result": mempool, "error": null, "id": "mempool"},
        ]))
    }

    /// What the client makes of an answer.
    async fn fetch(response: ResponseTemplate) -> Result<Mempool, RpcError> {
        let node = MockServer::start().await;
        Mock::given(method("POST"))
            .and(header("authorization", "Basic dGVzdDpwYXNz"))
            .and(body_partial_json(json!([{}, {}, {"params": [true]}])))
            .respond_with(response)
            .mount(&node)
            .await;
        client(node.uri(), password()).get_mempool().await
    }

    #[tokio::test]
    async fn all_transactions_are_read() {
        let mempool = json!({
            "a": {"vsize": 250, "weight": 1000, "fees": {"base": 0.00001}},
            // 0.00000116 * 1e8 is just below 116
            "b": {"vsize": 150, "fees": {"base": 0.00000116}},
            "free": {"weight": 400, "fees": {"base": 0.0}},
        });
        let expected = |transactions: &[(u64, u64)]| Mempool {
            chain: "main".to_string(),
            height: 850_000,
            transactions: transactions
                .iter()
                .map(|&(weight, fee)| MempoolTransaction::new(weight, fee))
                .collect(),
        };
        let mut read = fetch(answer(mempool)).await.unwrap();
        read.transactions.sort_by_key(|t| t.weight);
        assert_eq!(read, expected(&[(400, 0), (600, 116), (1000, 1000)]));
        assert_eq!(fetch(answer(json!({}))).await.unwrap(), expected(&[]));
    }

    #[tokio::test]
    async fn an_entry_that_cannot_be_read_fails_the_collection() {
        for entry in [
            json!({"weight": 0, "fees": {"base": 0.1}}),
            json!({"fees": {"base": 0.1}}),
            json!({"weight": 400}),
            json!({"weight": 400, "fees": {"base": -0.1}}),
            json!({"weight": "400", "fees": {"base": 0.1}}),
            json!({"vsize": u64::MAX, "fees": {"base": 0.1}}),
            json!(7),
        ] {
            let good = json!({"weight": 400, "fees": {"base": 0.1}});
            let error = fetch(answer(json!({"a": good, "b": entry}))).await;
            let error = error.expect_err(&entry.to_string()).to_string();
            assert_eq!(error, "1 of 2 mempool entries can't be read");
        }
    }

    #[tokio::test]
    async fn answers_without_a_mempool_listing_are_failures() {
        let ok = |body: Value| ResponseTemplate::new(200).set_body_json(body);
        let chain = json!({"chain": "main", "blocks": 1, "initialblockdownload": false});
        let height = json!({"result": chain, "error": null, "id": "height"});
        let info = json!({"result": {"loaded": true}, "error": null, "id": "info"});
        let warming = json!({"code": -28, "message": "Loading block index..."});
        for (response, expected) in [
            (answer(json!(["a", "b"])), "can't be read"),
            (answer(json!(null)), "can't be read"),
            (answer(json!({"size": 5, "bytes": 1000})), "entries that"),
            (answer_while(true, true, json!({})), "still syncing"),
            (answer_while(false, false, json!({})), "still loading"),
            (ok(json!([height, info])), "can't be read"),
            (ok(json!([height, height])), "can't be read"),
            (ok(json!({"result": {}, "id": "mempool"})), "can't be read"),
            (
                ResponseTemplate::new(200).set_body_string("<html>"),
                "can't be read",
            ),
            (
                ok(json!([height, info, {"result": null, "error": warming, "id": "mempool"}])),
                "answered with an error",
            ),
            (ResponseTemplate::new(500), "answered with an error"),
            (
                ResponseTemplate::new(307).insert_header("location", "/elsewhere"),
                "answered with an error",
            ),
            (ResponseTemplate::new(401), "refused the credentials"),
            (
                answer(json!({})).set_delay(Duration::from_secs(60)),
                "did not answer in time",
            ),
        ] {
            let reason = fetch(response).await.unwrap_err().public_reason();
            assert!(reason.contains(expected), "{expected}: {reason}");
        }
    }

    #[tokio::test]
    async fn a_node_that_cannot_be_reached_is_a_failure() {
        let port = std::net::TcpListener::bind("127.0.0.1:0").and_then(|l| l.local_addr());
        let gone = client(format!("http://{}", port.unwrap()), password());
        let result = gone.get_mempool().await;
        let reason = result.unwrap_err().public_reason();
        assert_eq!(reason, "the Bitcoin node can't be reached");
    }

    #[tokio::test]
    async fn a_new_cookie_is_used_without_a_restart() {
        let node = MockServer::start().await;
        for (login, status) in [("Basic YTox", 200), ("Basic YToy", 503)] {
            let response = match status {
                200 => answer(json!({})),
                status => ResponseTemplate::new(status),
            };
            let login = Mock::given(header("authorization", login));
            login.respond_with(response).mount(&node).await;
        }
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join(".cookie");
        let client = client(node.uri(), RpcAuth::CookieFile(path.clone()));

        let missing = client.get_mempool().await.unwrap_err();
        assert!(matches!(missing, RpcError::CookieFile { .. }));
        std::fs::write(&path, "a:1\n").unwrap();
        assert!(client.get_mempool().await.is_ok());
        std::fs::write(&path, "a:2").unwrap();
        let second = client.get_mempool().await.unwrap_err();
        assert_eq!(second.to_string(), "HTTP status 503 Service Unavailable");
        std::fs::write(&path, "secret").unwrap();
        let broken = client.get_mempool().await.unwrap_err();
        assert!(!format!("{:#}", anyhow::Error::from(broken)).contains("secret"));
    }
}
