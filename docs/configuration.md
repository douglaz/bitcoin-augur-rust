# Configuration

Each setting is taken from the first place that has it:

1. the command-line flag
2. the environment variable
3. the configuration file
4. the default

| Key in the file | Flag | Default |
|---|---|---|
| `server.host` | `--host` | `0.0.0.0` |
| `server.port` | `--port` | `8080` |
| `bitcoin_rpc.url` | `--rpc-url` | `http://localhost:8332` |
| `bitcoin_rpc.username` | `--rpc-username` | |
| `bitcoin_rpc.password` | `--rpc-password` | |
| `bitcoin_rpc.cookie_file` | `--rpc-cookie-file` | see [Credentials](#credentials) |
| `bitcoin_rpc.connect_timeout_secs` | `--rpc-connect-timeout-secs` | `10` |
| `bitcoin_rpc.timeout_secs` | `--rpc-timeout-secs` | `120` |
| `persistence.data_directory` | `--data-dir` | `mempool_data`, or `mempool_data_test` in test mode |
| `persistence.cleanup_days` | `--cleanup-days` | `30` |
| `persistence.init_from_store` | `--init-from-store` | `false` |
| `collector.interval_ms` | `--interval-secs`, in seconds | `30000` |
| `collector.min_fee_rate` | `--min-fee-rate` | `1` |
| `test_mode.enabled` | `--test-mode` | `false` |
| `test_mode.use_mock_data` | `--use-mock-data` | no effect, test mode always uses mock data |
| `log.filter` | `--log-filter` | `bitcoin_augur_server=info,bitcoin_augur=info` |

The environment variable is `AUGUR_` and the key in capitals, with `_` for the dot: `AUGUR_SERVER_PORT`,
`AUGUR_BITCOIN_RPC_COOKIE_FILE`. Three have a second name, used when the first is not set: `BITCOIN_RPC_USERNAME`,
`BITCOIN_RPC_PASSWORD` and, for the log filter, `RUST_LOG`.

An empty value in the environment or the file counts as not set.

In Kubernetes a service called `augur-server` sets `AUGUR_SERVER_PORT` to an address such as `tcp://10.0.0.1:8080`, and the
server does not start with it. Set `enableServiceLinks: false` for the pod, use `--port`, or give the service another name.

## The file

Name it with `--config` or `AUGUR_CONFIG`. Otherwise `augur.toml`, `augur.yaml` and `augur.json` in the working directory
are read if they exist, and the last one wins. [`default.yaml`](../bitcoin-augur-server/config/default.yaml) holds all
settings with their defaults.

Put a user name, a password or a path in quotes when it looks like a number: YAML reads the password `1e5` as 100000. The
server refuses such a value and names the setting.

## Settings that stop the start

The server does not start with a setting it can't use. The error names the setting. Examples are an unknown key in the
file, a named file that is missing, a time limit of 0, a negative number of days, and an interval of less than a second or of
30 minutes or more.

## The data folder

`persistence.data_directory` belongs to the network of the first node that was used with it, which is named in its file `chain`.
With a node on another network, such as signet in place of the main one, nothing is collected and `/health` says why: fees from
two networks would be wrong. Give each network a folder of its own.

A folder from before version 0.1.0 has no such file and goes to the first node, so start with the node that it came from. All
signets count as the same network.

It has a folder for each day in UTC. Those older than `persistence.cleanup_days` are deleted at the start and once a day, except
yesterday's, which a restart needs. While all of them are older nothing is deleted, because the clock may be wrong.

## Credentials

Use either a username and a password or a cookie file. The first place in the order above that has any of them decides
which. Setting both in the same place is an error. The username and the password may come from different places, such as
the username from the file and the password from the environment.

Without any credentials the cookie file of a local node is used, `~/.bitcoin/.cookie`. It is only sent to this machine:
with a node elsewhere the server does not start until credentials are set. The server reads a cookie file again for every
collection, so the node may restart and the file may be missing at first.

The server asks the node directly. It ignores proxy settings such as `HTTP_PROXY`, because the login would go to the proxy.

Other users of the machine can see flags. Prefer the environment or a file for the password. Credentials in the URL are
refused.

The server only needs four calls of the node. This line in `bitcoin.conf` gives a user called `augur` no others:

```ini
rpcwhitelist=augur:getblockchaininfo,getmempoolinfo,getrawmempool,getmempoolentry
```

Replace an older line for the same user: with two of them only the calls that are in both are allowed. As soon as there is any such
line, Bitcoin Core refuses every call of the users without one, `bitcoin-cli` with its cookie included. When they had full access
before and should keep it, also set `rpcwhitelistdefault=0`.

## Health check

`bitcoin-augur-server --health-check` asks the running server for its health and exits, with status 0 only when the fees can
be trusted. It uses the host and port of its own flags, environment and file, so give it the same ones as the server.

## Time limits

`bitcoin_rpc.connect_timeout_secs` limits connecting to the node and `bitcoin_rpc.timeout_secs` a whole collection,
until the last byte of the last answer. The first one takes longest, because it asks for the details of every transaction in the
mempool. After a failure the server tries again at the next interval, and only asks for what is still missing.

## Memory of the node

On Linux with glibc, the usual C library, each RPC thread of Bitcoin Core can keep the memory that its largest answer took, and
every collection may meet another thread. The list of a mempool with 160,000 transactions left about 60 MB in each thread of one
node. With 16 threads, the default since Bitcoin Core 29, this is about 1 GB, with `rpcthreads=64` about 4 GB, and it grows with
the mempool.

Start the node with `MALLOC_ARENA_MAX=1` in its environment, and the threads share this memory. Bitcoin Core
[describes it](https://github.com/bitcoin/bitcoin/blob/v30.2/doc/reduce-memory.md#linux-specific) and expects little or no
effect on speed.

The server itself keeps the snapshots of 24 hours in memory and each in a file on the disk. A shorter interval makes more of them.

## Access

The server listens on all network interfaces by default and lets any website read it. Fee quotes are public data. Set
`server.host` to `127.0.0.1` to keep it to the local machine.
