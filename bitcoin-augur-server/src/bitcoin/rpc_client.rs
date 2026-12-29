use super::Mempool;
use bitcoin_augur::MempoolTransaction;
use jiff::Timestamp;
use reqwest::{redirect::Policy, Client, StatusCode, Url};
use serde::Deserialize;
use serde_json::{json, value::RawValue, Value};
use std::collections::{HashMap, HashSet};
use std::fmt;
use std::path::PathBuf;
use std::time::{Duration, Instant};
use thiserror::Error;
use tokio::sync::Mutex;
use tracing::{debug, info};

/// How many transactions one request asks for
const ENTRIES_PER_REQUEST: usize = 1000;

/// How often a collection lists the mempool at most. It does so again when a block came
/// or a listed transaction is gone.
const MAX_LISTINGS: usize = 5;

/// On the main network a block takes this long about once in a thousand years.
const MAX_TIP_AGE: Duration = Duration::from_secs(3 * 60 * 60);

/// The longest answer in bytes. The IDs of a million transactions take 67 MB.
const MAX_ANSWER: usize = if cfg!(test) { 1 << 20 } else { 256 << 20 };

/// Bitcoin Core's error for a transaction that is not in the mempool
const NOT_IN_MEMPOOL: i32 = -5;

/// Bitcoin RPC configuration
#[derive(Clone)]
pub struct BitcoinRpcConfig {
    pub url: String,
    pub auth: RpcAuth,
    /// Limit for establishing the connection
    pub connect_timeout: Duration,
    /// Limit for a whole collection, until the last byte of the last answer
    pub timeout: Duration,
}

/// Without the path and the query of the URL. Some providers put an access token there.
impl fmt::Debug for BitcoinRpcConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let url = Url::parse(&self.url).map(|url| url.origin().ascii_serialization());
        f.debug_struct("BitcoinRpcConfig")
            .field("url", &url.unwrap_or_default())
            .field("auth", &self.auth)
            .field("connect_timeout", &self.connect_timeout)
            .field("timeout", &self.timeout)
            .finish()
    }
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
    HttpError(#[source] reqwest::Error),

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

    #[error("The answer is longer than {MAX_ANSWER} bytes")]
    TooLong,

    #[error("Invalid response: not one result for every call")]
    MissingResult,

    #[error("The node is still syncing the block chain")]
    Syncing,

    #[error("The newest block of the node is more than 3 hours old, or the clock is wrong")]
    OldTip,

    #[error("The node is still loading its saved mempool")]
    LoadingMempool,

    #[error("{unreadable} of {total} mempool entries can't be read")]
    UnreadableEntries { unreadable: usize, total: usize },

    #[error("The mempool changed during each of {MAX_LISTINGS} listings")]
    ChangingMempool,
}

impl From<reqwest::Error> for RpcError {
    /// The URL may hold an access token.
    fn from(error: reqwest::Error) -> Self {
        Self::HttpError(error.without_url())
    }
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
            Self::JsonError(_) | Self::MissingResult | Self::TooLong => {
                "the Bitcoin node gave an answer that can't be read"
            }
            Self::Syncing => "the Bitcoin node is still syncing",
            Self::OldTip => "the newest block of the Bitcoin node is more than 3 hours old, or the clock of the server is wrong",
            Self::LoadingMempool => "the Bitcoin node is still loading its mempool",
            Self::UnreadableEntries { .. } => "the mempool has entries that can't be read",
            Self::ChangingMempool => "the mempool changed during every attempt to read it",
        }
    }
}

/// Bitcoin RPC client for fetching mempool data
pub struct BitcoinRpcClient {
    client: Client,
    config: BitcoinRpcConfig,
    /// The mempool of the last collection by transaction ID. Weight and base fee stay the same
    /// while a transaction is in the mempool.
    known: Mutex<HashMap<String, MempoolTransaction>>,
}

/// The answer to one call. The result stays text until its type is known.
#[derive(Deserialize)]
struct RpcResponse {
    result: Option<Box<RawValue>>,
    error: Option<RpcErrorResponse>,
    id: usize,
}

impl RpcResponse {
    fn read<'a, T: Deserialize<'a>>(&'a self) -> Result<T, RpcError> {
        match (&self.error, &self.result) {
            (Some(RpcErrorResponse { code, message }), _) => Err(RpcError::RpcError {
                code: *code,
                message: message.clone(),
            }),
            (None, Some(result)) => Ok(serde_json::from_str(result.get())?),
            (None, None) => Err(RpcError::MissingResult),
        }
    }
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
    #[serde(default)]
    headers: u32,
    initialblockdownload: bool,
    /// The time in the newest block, from Bitcoin Core 23 on
    time: Option<i64>,
}

#[derive(Deserialize)]
struct MempoolInfo {
    loaded: bool,
    /// In BTC/kvB, never below `minrelaytxfee`
    #[serde(default)]
    mempoolminfee: f64,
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
        Ok(Self {
            client,
            config,
            known: Mutex::default(),
        })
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

    /// Makes several calls in one request. The answers are in the same order.
    async fn call(
        &self,
        calls: impl Iterator<Item = (&'static str, Value)>,
        (username, password): &(String, String),
        start: Instant,
    ) -> Result<Vec<RpcResponse>, RpcError> {
        let calls: Vec<_> = calls
            .enumerate()
            .map(|(id, (method, params))| {
                json!({"jsonrpc": "1.0", "id": id, "method": method, "params": params})
            })
            .collect();
        let mut response = self
            .client
            .post(&self.config.url)
            .basic_auth(username, Some(password))
            .timeout(self.config.timeout.saturating_sub(start.elapsed()))
            .json(&calls)
            .send()
            .await?;
        if !response.status().is_success() {
            return Err(RpcError::Status(response.status()));
        }
        let mut body = Vec::new();
        while let Some(chunk) = response.chunk().await? {
            if body.len() + chunk.len() > MAX_ANSWER {
                return Err(RpcError::TooLong);
            }
            body.extend_from_slice(&chunk);
        }
        let mut answers: Vec<RpcResponse> = serde_json::from_slice(&body)?;
        answers.sort_by_key(|answer| answer.id);
        if !answers.iter().map(|answer| answer.id).eq(0..calls.len()) {
            return Err(RpcError::MissingResult);
        }
        Ok(answers)
    }

    /// Gets the network, the current block height and all mempool transactions.
    ///
    /// Asks for the details of new transactions only. With `getrawmempool true` a node builds all of
    /// them at once, and each of its RPC threads can keep the hundreds of megabytes that this takes.
    pub async fn get_mempool(&self) -> Result<Mempool, RpcError> {
        debug!("Fetching blockchain height and mempool data");

        let start = Instant::now();
        let login = self.credentials().await?;
        let mut known = self.known.lock().await;
        for _ in 0..MAX_LISTINGS {
            let calls = [
                ("getblockchaininfo", json!([])),
                // Before the listing: a mempool that is loaded now is complete in the next answer.
                ("getmempoolinfo", json!([])),
                ("getrawmempool", json!([])),
                ("getblockchaininfo", json!([])),
            ];
            let time = Timestamp::now();
            let answers = self.call(calls.into_iter(), &login, start).await?;
            // The mempool is nearly empty in both states, so the fees would look right and be too low.
            let info: BlockchainInfo = answers[0].read()?;
            // A node that was off for some hours says `false` there while it catches up with the headers.
            // One block behind them is normal for a moment.
            if info.initialblockdownload || info.headers > info.blocks.saturating_add(1) {
                return Err(RpcError::Syncing);
            }
            let mempool: MempoolInfo = answers[1].read()?;
            if !mempool.loaded {
                return Err(RpcError::LoadingMempool);
            }
            let listed: HashSet<String> = answers[2].read()?;
            // The transactions of a new block would look as if they had never arrived.
            if answers[3].read::<BlockchainInfo>()?.blocks != info.blocks {
                debug!("A block came during the listing");
                continue;
            }
            // Without connections it still answers, and its mempool looks as if nothing arrived.
            // Test networks can go without a block for longer.
            let oldest = (time - MAX_TIP_AGE).as_second();
            if info.chain == "main" && info.time.is_some_and(|time| time < oldest) {
                return Err(RpcError::OldTip);
            }
            drop(answers);

            known.retain(|id, _| listed.contains(id));
            let new: Vec<_> = listed
                .iter()
                .filter(|id| !known.contains_key(*id))
                .collect();
            let mut gone = 0;
            let mut unreadable = 0;
            for ids in new.chunks(ENTRIES_PER_REQUEST) {
                let calls = ids.iter().map(|id| ("getmempoolentry", json!([id])));
                let answers = self.call(calls, &login, start).await?;
                for (id, answer) in ids.iter().zip(answers) {
                    match answer.read::<MempoolEntry>().map(|e| e.transaction()) {
                        Ok(Some(transaction)) => {
                            known.insert(id.to_string(), transaction);
                        }
                        Err(RpcError::RpcError { code, .. }) if code == NOT_IN_MEMPOOL => gone += 1,
                        Ok(None) | Err(RpcError::JsonError(_)) => unreadable += 1,
                        Err(e) => return Err(e),
                    }
                }
            }
            // Fees from a part of the mempool would look right and be too low.
            if unreadable > 0 {
                let total = listed.len();
                return Err(RpcError::UnreadableEntries { unreadable, total });
            }
            if gone == 0 {
                info!(
                    "Fetched {count} mempool transactions at height {height}, {new} of them new",
                    count = known.len(),
                    height = info.blocks,
                    new = new.len()
                );
                return Ok(Mempool {
                    chain: info.chain,
                    height: info.blocks,
                    time,
                    min_fee_rate: mempool.mempoolminfee * 100_000.0,
                    transactions: known.values().copied().collect(),
                });
            }
            // They were mined or replaced after the listing. A new one has what came in their place.
            debug!("{gone} listed transactions were gone");
        }
        Err(RpcError::ChangingMempool)
    }
}

#[cfg(test)]
#[path = "../../tests/common/node.rs"]
mod node;

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use wiremock::matchers::{header, method};
    use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate};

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

    fn answer(mempool: Value) -> impl Fn(&Request) -> ResponseTemplate + Clone {
        answer_while(false, true, mempool)
    }

    fn answer_while(
        syncing: bool,
        loaded: bool,
        mempool: Value,
    ) -> impl Fn(&Request) -> ResponseTemplate + Clone {
        let chain = json!({"chain": "main", "blocks": 850_000, "initialblockdownload": syncing});
        move |request: &Request| node::answer(request, &chain, loaded, &mempool)
    }

    async fn answer_with(node: &MockServer, response: impl Respond + 'static) {
        node.reset().await;
        Mock::given(method("POST"))
            .and(header("authorization", "Basic dGVzdDpwYXNz"))
            .respond_with(response)
            .mount(node)
            .await;
    }

    /// What the client makes of an answer.
    async fn fetch(response: impl Respond + 'static) -> Result<Mempool, RpcError> {
        let node = MockServer::start().await;
        answer_with(&node, response).await;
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
        let mut read = fetch(answer(mempool)).await.unwrap();
        assert_eq!((read.chain.as_str(), read.height), ("main", 850_000));
        assert!((read.min_fee_rate - 2.345).abs() < 1e-9);
        read.transactions.sort_by_key(|t| t.weight);
        let expected = [(400, 0), (600, 116), (1000, 1000)];
        let expected = expected.map(|(weight, fee)| MempoolTransaction::new(weight, fee));
        assert_eq!(read.transactions, expected);
        let empty = fetch(answer(json!({}))).await.unwrap();
        assert_eq!((empty.chain.as_str(), empty.height), ("main", 850_000));
        assert_eq!(empty.transactions, []);
    }

    #[tokio::test]
    async fn the_mempool_is_listed_again_when_a_transaction_was_gone() {
        let entry = json!({"weight": 400, "fees": {"base": 0.1}});
        let before = answer(json!({"kept": entry, "replaced": null}));
        let after = answer(json!({"kept": entry, "replacement": entry}));
        for (listings_before, requests, expected) in
            [(1, 4, Some(2)), (4, 10, Some(2)), (5, 10, None)]
        {
            let node = MockServer::start().await;
            let listings = std::sync::atomic::AtomicUsize::new(0);
            let (before, after) = (before.clone(), after.clone());
            let response = move |request: &Request| {
                let listing = request.body_json::<Vec<Value>>().unwrap().len() == 4;
                let old = listings.fetch_add(listing.into(), std::sync::atomic::Ordering::SeqCst);
                let current = old + usize::from(listing);
                if current > listings_before {
                    after(request)
                } else {
                    before(request)
                }
            };
            answer_with(&node, response).await;
            let result = client(node.uri(), password()).get_mempool().await;
            let reason = "the mempool changed during every attempt to read it";
            match expected {
                Some(count) => assert_eq!(result.unwrap().transactions.len(), count),
                None => assert_eq!(result.unwrap_err().public_reason(), reason),
            }
            assert_eq!(node.received_requests().await.unwrap().len(), requests);
        }
    }

    #[tokio::test]
    async fn the_mempool_is_listed_again_when_a_block_came_meanwhile() {
        let chain =
            |blocks: u32| json!({"chain": "main", "blocks": blocks, "initialblockdownload": false});
        for (blocks_during_listings, expected) in [(1, Some(850_001)), (5, None)] {
            let listings = std::sync::atomic::AtomicU32::new(0);
            let response = move |_: &Request| {
                let before = listings.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                let blocks = |listings: u32| chain(850_000 + listings.min(blocks_during_listings));
                let results = [
                    blocks(before),
                    json!({"loaded": true}),
                    json!([]),
                    blocks(before + 1),
                ];
                let answers = results.iter().enumerate();
                let answers = answers.map(|(id, result)| json!({"result": result, "id": id}));
                ResponseTemplate::new(200).set_body_json(answers.collect::<Value>())
            };
            let result = fetch(response).await;
            match expected {
                Some(height) => assert_eq!(result.unwrap().height, height),
                None => assert!(matches!(result, Err(RpcError::ChangingMempool))),
            }
        }
    }

    #[tokio::test]
    async fn only_new_transactions_are_asked_for_in_small_requests() {
        let node = MockServer::start().await;
        let client = client(node.uri(), password());
        // The weight tells when a transaction was read.
        let mempool = |ids: std::ops::Range<u32>, weight: u64| {
            let entry = json!({"weight": weight, "fees": {"base": 0.1}});
            answer(ids.map(|id| (id.to_string(), entry.clone())).collect())
        };
        for (ids, weight, requests, expected) in [
            (0..2500, 400, vec![4, 1000, 1000, 500], [2500, 0]),
            (10..2503, 800, vec![4, 3], [2490, 3]),
            (10..2503, 800, vec![4], [2490, 3]),
            (0..10, 800, vec![4, 10], [0, 10]),
        ] {
            answer_with(&node, mempool(ids, weight)).await;
            let read = client.get_mempool().await.unwrap().transactions;
            let count = |weight| read.iter().filter(|t| t.weight == weight).count();
            assert_eq!([count(400), count(800)], expected);
            let received = node.received_requests().await.unwrap();
            let calls = received
                .iter()
                .map(|r| r.body_json::<Vec<Value>>().unwrap());
            assert_eq!(calls.map(|c| c.len()).collect::<Vec<_>>(), requests);
        }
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
        let height = json!({"result": chain, "error": null, "id": 0});
        let info = json!({"result": {"loaded": true}, "error": null, "id": 1});
        let twice = json!({"result": [], "error": null, "id": 1});
        let last = json!({"result": chain, "error": null, "id": 3});
        let listing = |result: Value, error: Value| {
            ok(json!([height, info, {"result": result, "error": error, "id": 2}, last]))
        };
        let warming = json!({"code": -28, "message": "Loading block index..."});
        for (response, expected) in [
            (listing(json!({"a": {}}), json!(null)), "can't be read"),
            (listing(json!(null), json!(null)), "can't be read"),
            (listing(json!(null), warming), "answered with an error"),
            (ok(json!([height, info])), "can't be read"),
            (ok(json!([height, info, twice, last])), "can't be read"),
            (ok(json!({"result": {}, "id": 0})), "can't be read"),
            (
                ResponseTemplate::new(200).set_body_string("<html>"),
                "can't be read",
            ),
            (ResponseTemplate::new(500), "answered with an error"),
            (
                ResponseTemplate::new(307).insert_header("location", "/elsewhere"),
                "answered with an error",
            ),
            (ResponseTemplate::new(401), "refused the credentials"),
            (
                ok(json!([])).set_delay(Duration::from_secs(60)),
                "did not answer in time",
            ),
        ] {
            let reason = fetch(response).await.unwrap_err().public_reason();
            assert!(reason.contains(expected), "{expected}: {reason}");
        }
        for (syncing, loaded, expected) in [(true, true, "syncing"), (false, false, "loading")] {
            let result = fetch(answer_while(syncing, loaded, json!({}))).await;
            let reason = result.unwrap_err().public_reason();
            assert!(reason.contains(expected), "{expected}: {reason}");
        }
    }

    #[tokio::test]
    async fn a_node_behind_its_headers_is_syncing() {
        for (headers, behind) in [(850_001, false), (850_002, true)] {
            let chain = json!({"chain": "main", "blocks": 850_000, "headers": headers, "initialblockdownload": false});
            let result = fetch(move |r: &Request| node::answer(r, &chain, true, &json!({}))).await;
            assert_eq!(result.is_err(), behind);
            assert_eq!(matches!(result, Err(RpcError::Syncing)), behind);
        }
    }

    #[tokio::test]
    async fn a_main_node_without_a_new_block_for_hours_is_cut_off() {
        let now = Timestamp::now().as_second();
        for (network, age, cut_off) in [
            ("main", 3 * 3600 - 60, false),
            ("main", 3 * 3600 + 60, true),
            ("signet", 3 * 3600 + 60, false),
        ] {
            let chain = json!({"chain": network, "blocks": 850_000, "time": now - age, "initialblockdownload": false});
            let result = fetch(move |r: &Request| node::answer(r, &chain, true, &json!({}))).await;
            assert_eq!(result.is_err(), cut_off);
            assert_eq!(matches!(result, Err(RpcError::OldTip)), cut_off);
        }
    }

    #[tokio::test]
    async fn an_answer_without_end_is_refused() {
        for (size, refused) in [(MAX_ANSWER, false), (MAX_ANSWER + 1, true)] {
            let long = ResponseTemplate::new(200).set_body_string(" ".repeat(size));
            let error = fetch(long).await.unwrap_err();
            assert_eq!(matches!(error, RpcError::TooLong), refused, "{error}");
            assert_eq!(matches!(error, RpcError::JsonError(_)), !refused, "{error}");
        }
    }

    #[tokio::test]
    async fn the_time_limit_is_for_all_requests_together() {
        let entries: Value = (0..5000)
            .map(|id| {
                (
                    id.to_string(),
                    json!({"weight": 400, "fees": {"base": 0.1}}),
                )
            })
            .collect();
        let mempool = answer(entries);
        // Six requests, each within the limit of half a second
        let slow = move |request: &Request| mempool(request).set_delay(Duration::from_millis(200));
        let node = MockServer::start().await;
        answer_with(&node, slow).await;
        let result = client(node.uri(), password()).get_mempool().await;
        let reason = result.unwrap_err().public_reason();
        assert_eq!(reason, "the Bitcoin node did not answer in time");
        let requests = node.received_requests().await.unwrap().len();
        assert!((2..6).contains(&requests), "{requests}");
    }

    #[tokio::test]
    async fn a_node_that_cannot_be_reached_is_a_failure() {
        let port = std::net::TcpListener::bind("127.0.0.1:0").and_then(|l| l.local_addr());
        // Some providers put an access token into the path or the query.
        let url = format!("http://{}/hunter2?key=hunter2", port.unwrap());
        let error = client(url, password()).get_mempool().await.unwrap_err();
        assert_eq!(error.public_reason(), "the Bitcoin node can't be reached");
        let logged = format!("{:#}", anyhow::Error::from(error));
        assert!(!logged.contains("hunter2"), "{logged}");
    }

    #[tokio::test]
    async fn a_new_cookie_is_used_without_a_restart() {
        let node = MockServer::start().await;
        for (login, status) in [("Basic YTox", 200), ("Basic YToy", 503)] {
            let good = answer(json!({}));
            let response = move |request: &Request| match status {
                200 => good(request),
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
