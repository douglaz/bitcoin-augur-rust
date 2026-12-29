# Changelog

Versions follow [Semantic Versioning](https://semver.org). Before 1.0, a new minor version may need changes from its users.

## Unreleased

### Fixed

- Fees from a collection are not below what the node accepted at that time (`mempoolminfee`). When the mempool of the node is full, that is above its usual minimum, and the quotes could be lower.
- In `/fees`, a longer wait has a fee when a shorter one has a fee at the same confidence. In rare histories it had none.
- `/fees/target/{blocks}` answers with a `503` error, as `/fees` does, until there has been a collection or stored snapshots were loaded for fees (`persistence.init_from_store`). It sent an empty answer, or stored fees although that setting was off.
- On the main network a collection fails when the newest block of the node is more than 3 hours old. A node that has lost its connections counted as healthy, and its fees became too low. This needs Bitcoin Core 23 or later.
- `/fees/target/4.5` gives the fees for 4 blocks. They could be lower than those for 5 blocks.

## 0.3.0

What you may have to change: `collector.interval_ms` must be at least 1000, and `FeeEstimator::with_config` refuses two block targets with the same whole number.

### Changed

- Fees for a single target are no longer refused when more than eight are asked for at once. The part of the calculation that all targets share is done once per collection. The fees are the same.
- The library has `FeeEstimator::prepare` and `estimate_prepared`, for many estimates from the same snapshots.
- A past fee reads the snapshots that its calculation compares, not all of the 24 hours before it. With one every 30 seconds this is typically about a tenth of the files. The fees are the same.
- A collection interval of less than a second is refused. Stored snapshots have whole seconds in their names, so those of the same second and block height replaced each other.
- When opening a day folder of stored snapshots fails, the server warns and uses the other days. Before, past fees whose time reached that day failed, and a start could load no history.
- The block targets in an answer are in the order of their numbers.
- When the height of the chain changes while the node lists its transactions, the server lists them again, up to five times in all. Before, the fees could be slightly too low.
- Deleting old snapshots keeps yesterday's, also with `cleanup_days: 0`. 0.2.1 deletes them, so set at least 1 before you go back to it.
- Stored snapshots take less space on the disk. Old files still load, and 0.2.1 reads the new ones.
- `FeeEstimator::with_config` refuses two block targets with the same whole number, such as 6.2 and 6.7. Only one of them was in the estimate.

### Documentation

- How to keep a node with many RPC threads from holding gigabytes of memory for its answers: [Memory of the node](https://github.com/douglaz/bitcoin-augur-rust/blob/v0.3.0/docs/configuration.md#memory-of-the-node).

## 0.2.1

**Update if clients that you do not trust can reach the server directly.** Any of them can block it for everybody.

### Fixed

- A client that sent many requests and never read the answers kept its connection for ever. 400 of them stopped `/fees` and `/health` for everybody else. Now the server closes a connection after one answer, and 60 seconds after it accepted it in any case. A client has to open a new one for each request.
- `/historical_fee` marks fees with `"stale": true` when they were too old to trust at the time asked for, as `/fees` does.
- A snapshot has the time at which the node was asked for its transactions. It was the time after the download, so the fees could be too high for a while after a start with a slow connection to the node.
- A collection fails while the node is more than one block behind the newest block header it knows. Such a node, for example after some hours off, can still list transactions that are already in a block.
- The server no longer writes the path and the query of `bitcoin_rpc.url` to its log. Some providers put an access token there.
- An answer of the node that is longer than 256 MiB is refused. It could use up the memory of the machine.

## 0.2.0

**Update if you run 0.1.0 against a node with a memory limit.** 0.1.0 can make a Bitcoin node run out of memory.

### Fixed

- 0.1.0 asked the node for the details of the whole mempool every time. A node with a full mempool and many RPC threads kept more and more memory for these answers, until the system stopped it. Now the server lists the transactions and asks for the details of new ones only. In a test with 117,000 transactions and 64 threads, the node behind 0.1.0 used up 8 GB in 14 minutes. Behind this version it used less than 1.7 GB after as many collections as there are in a day. In the second half of the test it still grew, by about 0.3 GB per day's worth of collections.

### New

- Answers with fees name their `network`, such as `main` or `signet`, once the server knows it. A wallet can then refuse fees of another one.

### Before you update

- A node that limits this user with `rpcwhitelist` must now allow `getmempoolentry` too. See [the configuration guide](https://github.com/douglaz/bitcoin-augur-rust/blob/v0.2.0/docs/configuration.md#credentials).
- `bitcoin_rpc.timeout_secs` now limits all requests of a collection together. The first collection after a start asks for every transaction in the mempool, so raise the limit if you had set a tight one. The default is 120 seconds.

## 0.1.0

The first release: a server that estimates Bitcoin fees from the mempool history of a Bitcoin Core node, and the library it uses.

### What it does

- Estimates the fee rate for a confirmation within 3 to 144 blocks, at 5%, 20%, 50%, 80% and 95% confidence. For the same snapshots the quotes equal those of Block's Augur 0.3.3, except as described below.
- Keeps 30 days of snapshots on disk and answers which fees it would have quoted in the past.
- `/health` and `"stale": true` tell when the node fails and the fees are too old to trust.
- Comes as a static Linux binary, and as a container image that holds nothing else and does not run as root.

### How it differs from Block's version

It gives no quote or an error where Block's answer can't be right: for more than 144 blocks, when no fee rate is high enough at the inflow of the last 30 minutes, and when no block is certain enough in the time asked for. The [implementation notes](https://github.com/douglaz/bitcoin-augur-rust/blob/v0.1.0/IMPLEMENTATION_NOTES.md) list every difference.

### Known limits

- Nobody has tested here how often transactions at these fees really confirm in time.
- There is no build for `arm64`, only for `x86_64` Linux.
- The server has no login, and any website may read it. Without `server.host` it listens on all network interfaces.

### If you used an image from before this release

Images used to be published from every change on master, as `latest`, `master`, a date or a commit. From now on only releases are published, and `latest` is the newest one. The old images are not updated.

- **Settings:** a flag wins over the environment, the environment over the file, and the file over the default. Before, the defaults of the flags replaced most of the file. A setting in your file that had no effect until now has one.
- **User:** the server runs as user and group 65532, not as root.
- **Data folder:** snapshots are in `/data/mempool_data`, not in `/mempool_data`. The new user must own them. Start with the node that they came from. To keep those in a volume called `old-volume`, run this once and then mount it with `--volume old-volume:/data/mempool_data`:

  ```sh
  docker run --rm --volume old-volume:/old alpine chown -R 65532:65532 /old
  ```

- **Configuration file:** `augur.toml`, `augur.yaml` and `augur.json` are looked for in `/data`, not in `/`.
- **Tools:** there is no shell, `curl`, `bitcoin-cli` or anything else in the image. A health check that ran `curl` must become `/bin/bitcoin-augur-server --health-check`, which the image already does by itself.
- **Errors at the start:** the server stops at an unknown key in the file, a value it can't use, or a node on another machine without a login. Before, it ignored these or went on without fees.
- **Errors in answers:**
  - `/health` answers 503 when the fees can't be trusted. Before, it always said `OK`.
  - More than 144 blocks is a 400 error. Before, up to 1000 were accepted.
  - A new server has no quotes until its second collection. Before, it answered with the lowest fee rate.
  - Too many calculations at once are a 503 error.
