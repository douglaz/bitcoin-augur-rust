# HTTP API

All answers are JSON, except the `OK` of `/health`. Fee rates are in sat/vB with up to four decimals, and times are in UTC.

## `GET /fees`

The latest fees for 3, 6, 9, 12, 18, 24, 36, 48, 72, 96 and 144 blocks, each at 5%, 20%, 50%, 80% and 95% confidence:

```json
{
  "mempool_update_time": "2026-08-30T12:00:00.000Z",
  "network": "main",
  "estimates": {
    "6": {
      "probabilities": {
        "0.05": { "fee_rate": 2.5 },
        "0.95": { "fee_rate": 12.3 }
      }
    }
  }
}
```

- `mempool_update_time` is the time of the newest snapshot the fees come from.
- `network` is the network the fees are for, as Bitcoin Core names it: `main`, `test`, `testnet4`, `signet` or `regtest`. For
  the invented data of test mode it is `test mode`. The field is missing while the server does not know the network: before the
  first collection with a new data folder or one from before version 0.1.0, or when the file `chain` in it is damaged.
  Version 0.1.0 never sends it.
- A target or a confidence without a quote is missing. A new server quotes nothing (`"estimates": {}`) until it has seen the
  same block height twice, normally after the second collection.
- `"stale": true` means that the fees are too old to trust, for the reason that `/health` gives. Otherwise the field is missing.

No fee is below what the node accepts at the time of the collection (`mempoolminfee`). That rises when its mempool is full. Fees from
stored snapshots, after a start and in `/historical_fee`, don't know it.

Until the first collection the answer is a `503` error, here and for a single target, unless `persistence.init_from_store` is on and there are stored snapshots.

## `GET /fees/target/{blocks}`

The fees for one target from 3 to 144 blocks, in the same format. A fraction such as `4.5` gets the fees for
the whole number below it. Other numbers get a `400` error.

A target asked for alone can cost more than the same one in `/fees`. There, a longer target never costs more than a shorter one.

## `GET /historical_fee?timestamp={seconds}`

The fees as they would have been quoted at a Unix time, from the snapshots stored in the 24 hours before it. The time must be
in the last 365 days, and snapshots are deleted after 30 days unless `persistence.cleanup_days` says otherwise.
When the newest of them was already too old to trust at that time, the answer has `"stale": true`, as `/fees` had it.

Without a quote for that time the answer is a `404` error. Two of these are calculated at the same time. Beyond that the
answer is a `503` error; try again.

## `GET /health`

`OK` when the fees can be trusted. Otherwise a `503` error with the reason:

- before the first successful collection;
- when none has succeeded for three collection intervals, or for 90 seconds if that is longer. A collection also fails while the
  node is still syncing, is more than one block behind the newest block header it knows, or is loading its saved mempool, because its fees could be wrong, and when the node is on another network
  than the stored snapshots. On the main network it also fails when the newest block is more than 3 hours old, because the node has probably lost
  its connections. The clock of the server must be right for this. Nodes before Bitcoin Core 23 don't send the time of the block, so they are not checked.

The server can't see that a mempool is thinner than those of other nodes. After hours without a connection, or a start without its
saved mempool, a node only knows what has arrived since. Its fees are then too low until the mempool has filled up again.

## Errors

```json
{ "error": "bad_request", "message": "Invalid number of blocks: must be between 3 and 144" }
```

| Status | `error` | Cause |
|---|---|---|
| 400 | `bad_request` | a target or a time out of range |
| 404 | `not_found` | no data for the time asked for |
| 500 | `internal_error` | a fault in the server; its log has the details |
| 503 | `service_unavailable` | no fees yet, fees that can't be trusted, or too many requests for past fees at once |

A value that is not a number, or a missing one, gets a `400` with plain text. An unknown path gets a `404` without a body.
Messages never hold addresses, paths or credentials.

## Connections

The server speaks HTTP/1.1. It serves 400 connections at once, and more have to wait. It closes a connection
after one answer, when no complete request has come within 30 seconds, and 60 seconds after it accepted it in any case. Clients
must not send a second request over it. The head of a request may have 16 KiB; a longer one gets the status `431`.

There is no limit for a single client, so one can still take all connections by opening new ones all the time. Put a web server
that limits each client in front of it when strangers can reach it, and one that keeps answers for a while when many clients come.

## Access

There is no login, and any website may read the API, because fee quotes are public data. Set
[`server.host`](configuration.md#access) to `127.0.0.1` to keep it to the local machine.
