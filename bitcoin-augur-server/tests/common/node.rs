//! A Bitcoin node for tests that answers each call of a request.

use serde_json::{json, Value};
use wiremock::{Request, ResponseTemplate};

/// The answers of a node with these mempool entries by transaction ID. One that is `null` is gone
/// after the listing.
pub fn answer(request: &Request, chain: &Value, loaded: bool, entries: &Value) -> ResponseTemplate {
    let calls: Vec<Value> = request.body_json().unwrap();
    let answer = |call: &Value| {
        let result = match call["method"].as_str().unwrap() {
            "getblockchaininfo" => chain.clone(),
            "getmempoolinfo" => json!({"loaded": loaded, "mempoolminfee": 0.00000123}),
            "getrawmempool" => {
                // The details of all transactions at once make a node run out of memory.
                assert_eq!(call["params"], json!([]));
                let entries = entries.as_object();
                entries.map_or(Value::Null, |e| e.keys().cloned().collect())
            }
            "getmempoolentry" => entries[call["params"][0].as_str().unwrap()].clone(),
            other => panic!("unexpected call of {other}"),
        };
        let error = match result {
            Value::Null => json!({"code": -5, "message": "Transaction not in mempool"}),
            _ => Value::Null,
        };
        json!({"result": result, "error": error, "id": call["id"]})
    };
    ResponseTemplate::new(200).set_body_json(calls.iter().map(answer).collect::<Value>())
}
