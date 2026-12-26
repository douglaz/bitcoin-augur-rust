# Bitcoin Augur in Rust

[![Checks](https://github.com/douglaz/bitcoin-augur-rust/actions/workflows/checks.yml/badge.svg)](https://github.com/douglaz/bitcoin-augur-rust/actions/workflows/checks.yml)
[![Apache 2.0 License](https://img.shields.io/badge/license-Apache%202.0-blue.svg)](LICENSE)

Estimates Bitcoin transaction fees from the history of a node's mempool: which fee rate gets a transaction into a block
within a given number of blocks, at a given confidence. It is an unofficial Rust version of
[Augur](https://github.com/block/bitcoin-augur) by Block, Inc., as a library and as an HTTP server for a Bitcoin Core node.

**What is not known:** nobody has tested here how often transactions at these fees really confirm in time. The checks show
that the quotes are the ones Block's method gives, not that the method predicts well.

## Quick start

Download the server for `x86_64` Linux. It is one file that needs no others:

```sh
version=0.1.0
release=https://github.com/douglaz/bitcoin-augur-rust/releases/download/v$version
curl --fail --fail-early --location --remote-name-all "$release/bitcoin-augur-server-$version-x86_64-linux" "$release/SHA256SUMS" &&
sha256sum --check SHA256SUMS &&
install -m 755 "bitcoin-augur-server-$version-x86_64-linux" bitcoin-augur-server
```

Try it without a node. Test mode invents a small mempool and keeps it apart, in `mempool_data_test`:

```sh
./bitcoin-augur-server --host 127.0.0.1 --test-mode
```

Or do the same with the container image, which holds the same file and nothing else:

```sh
docker run --rm --name augur --publish 127.0.0.1:8080:8080 ghcr.io/douglaz/bitcoin-augur-rust:0.1.0 --test-mode
```

In another terminal:

```sh
curl http://127.0.0.1:8080/health
curl http://127.0.0.1:8080/fees/target/6
```

The first quotes come after the second collection, about 30 seconds after the start. Until then `estimates` is empty.

### With your node

On the machine of the node, the server finds the login of Bitcoin Core in `~/.bitcoin/.cookie`:

```sh
./bitcoin-augur-server --host 127.0.0.1
```

For a node elsewhere, set its address and the login:

```sh
export AUGUR_BITCOIN_RPC_USERNAME=myuser
export AUGUR_BITCOIN_RPC_PASSWORD=mypass
./bitcoin-augur-server --host 127.0.0.1 --rpc-url http://192.0.2.10:8332
```

Bitcoin Core has no encryption, so anyone between the two machines can read the login. Use a network that you trust, or a tunnel.

Bitcoin Core 29.1 and later relay from 0.1 sat/vB. Add `--min-fee-rate 0.1` to count and quote fee rates below 1 sat/vB.

Without `--host` the server listens on all network interfaces. It has no login, and any website may read it.

[The container guide](docs/container.md) shows the same for the image, with Compose and Kubernetes.

### Build it yourself

With [Nix](https://nixos.org/download/) and its flakes you get the very file of the release. Compare its checksum with
`SHA256SUMS`:

```sh
nix build github:douglaz/bitcoin-augur-rust/v0.1.0#bitcoin-augur-server
sha256sum result/bin/bitcoin-augur-server
```

Without Nix you need Rust 1.89 and a C compiler:

```sh
git clone https://github.com/douglaz/bitcoin-augur-rust.git
cd bitcoin-augur-rust
cargo build --release --locked
./target/release/bitcoin-augur-server --version
```

## The server

| Request | Answer |
|---|---|
| `GET /fees` | fee rates for 3 to 144 blocks at 5%, 20%, 50%, 80% and 95% confidence |
| `GET /fees/target/{blocks}` | the same for one target from 3 to 144 blocks |
| `GET /historical_fee?timestamp={seconds}` | the fees as they were at a time in the last year, from stored snapshots |
| `GET /health` | `OK`, or status 503 and the reason why the fees can't be trusted now |

```json
{
  "mempool_update_time": "2026-08-30T12:00:00.000Z",
  "network": "main",
  "estimates": {
    "6": { "probabilities": { "0.05": { "fee_rate": 2.5 }, "0.95": { "fee_rate": 12.3 } } }
  }
}
```

Fee rates are in sat/vB. [The API guide](docs/api.md) has the details and the errors.

- It asks the node for its mempool every 30 seconds and keeps snapshots on disk for 30 days, so that a restart does not
  start from nothing.
- When the node fails, `/health` says so and old fees are marked `"stale": true`.
- Every setting can come from a flag, the environment or a file: see [the configuration guide](docs/configuration.md).

## The library

```toml
[dependencies]
bitcoin-augur = { git = "https://github.com/douglaz/bitcoin-augur-rust", tag = "v0.1.0" }
jiff = "1"
```

```rust
use bitcoin_augur::{FeeEstimator, MempoolSnapshot, MempoolTransaction};
use jiff::Timestamp;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    // Weight in weight units and fee in satoshis. These pay 10 and 8 sat/vB.
    let waiting = vec![
        MempoolTransaction::new(400, 1000),
        MempoolTransaction::new(600, 1200),
    ];
    // Take one snapshot every 30 seconds or so, and keep those of the last 24 hours.
    let first: Timestamp = "2026-06-15T12:00:00Z".parse()?;
    let second: Timestamp = "2026-06-15T12:00:30Z".parse()?;
    let snapshots = [
        MempoolSnapshot::from_transactions(waiting.clone(), 850_000, first),
        MempoolSnapshot::from_transactions(waiting, 850_000, second),
    ];

    let estimate = FeeEstimator::new().calculate_estimates(&snapshots, None)?;
    // This mempool fits in one block, so the lowest fee rate is enough.
    assert_eq!(estimate.get_fee_rate(6, 0.95), Some(1.0));
    Ok(())
}
```

There is no quote before two snapshots of the same block height, at least a second apart, are in the last 30 minutes.

## How it differs from Block's version

For the same snapshots the quotes equal those of Augur 0.3.3. The tests compare 33,000 with
[recorded answers](bitcoin-augur/tests/reference/README.md) of its published jar. On purpose, this version gives no quote or an
error where Block's answer can't be right, for example:

- for more than 144 blocks, where the formula turns around and quotes explode or vanish;
- when no fee rate is high enough at the inflow of the last 30 minutes;
- when no block is certain enough in the time asked for.

[The implementation notes](IMPLEMENTATION_NOTES.md) list every difference.

## Documentation

- [API](docs/api.md): requests, answers and errors
- [Configuration](docs/configuration.md): every setting, credentials, time limits
- [Container image](docs/container.md): with a node, Compose, health and Kubernetes
- [Changelog](CHANGELOG.md): what is in each release, and what changes for you
- [Implementation notes](IMPLEMENTATION_NOTES.md): the method and the differences from Block's version
- [Proofs](formal/README.md): the fee rules in Lean, what is proved about them and what is not
- [Development](docs/development.md): the checks, recorded answers and mutation tests
- [Conventions](CONVENTIONS.md): how the code is written

Report problems as [issues](https://github.com/douglaz/bitcoin-augur-rust/issues). The licence is
[Apache 2.0](LICENSE). The method is by Block, Inc.
