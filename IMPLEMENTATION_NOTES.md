# Implementation notes

This is a Rust version of [Block's Kotlin library](https://github.com/block/bitcoin-augur) that estimates Bitcoin fees from
mempool history. The target is Augur 0.3.3: for the same snapshots and settings, every quoted fee equals Block's, except where
the next section says otherwise. Neither version has been tested here against real confirmations.

## Differences from Augur 0.3.3

This version gives no quote, or an error, where Block's answer cannot be right:

- **Targets above 144 blocks are refused.** The 24-hour inflow is weighted `1 - (1 - target / 144)^2` against the
  30-minute inflow. That falls again after 144 blocks and is negative after 288, where quotes explode or vanish. Block
  allows up to 1008 blocks.
- **NaN and infinite settings are refused.**
- **No quote where no block is expected**, such as 1 block at 95% confidence. Block answers with the minimum there, and
  that answer also lowers the ones for longer targets.
- **No quote when no fee rate is high enough at the inflow of the last 30 minutes.** Block counts that as a bucket above the
  highest one, averages it with the 24-hour result, and can still quote. When a shorter target of the same estimate has a quote at that
  confidence, the longer one gets it too.
- **Custom targets may come in any order.** Block's version only gives consistent answers when they are ascending.

One difference is a matter of rounding:

- **Weight that exactly fills the expected blocks.** Block's version adds the inflow block by block, and rounding can leave
  a tiny rest that moves the quote up. This version adds it once, which is exact when the inflow is a whole number and can
  still round either way when it is not. In 18,000 quotes from histories made of round numbers, 4 differed, by up to 15%,
  and this version was right in all 4. None did in the recorded answers or in random histories.

Targets without any quote are missing from the result, where Block's version keeps an empty entry.

Behaviour that is the same and worth knowing:

- There is no quote until the snapshots of the last 30 minutes cover at least a second in total between the first and the
  last one of each block height. This is so after a start, and after a gap in the data.
- An empty mempool with enough history is quoted at the fee floor.
- The fee floor is 1 sat/vB unless set (`FeeEstimator::with_min_fee_rate`, `--min-fee-rate`). Transactions below it are
  ignored. Bitcoin Core 29.1 and later relay from 0.1 sat/vB.
- A target with a fraction counts the blocks to expect for all of it, but the inflow for its whole number only. Its quote can
  therefore be too low. The server cuts the fraction off.
- Every transaction counts at its own fee rate. Miners take a cheap parent together with a child that pays for it, so with many of those the
  quotes can be too low, or sometimes too high. A transaction without a fee is not counted at all.
- A custom target is estimated alone, so `/fees/target/6` can be higher than the 6-block fee in `/fees`, which is never
  above the one for 3 blocks.

Earlier versions raised fees so that higher confidence never costs less. Up to 144 blocks that never changes a result,
because fewer expected blocks never lower the simulated fee, so the step is gone.

## How parity is tested

`bitcoin-augur/tests/reference/` holds the answers of Block's published jar for 400 mempool histories at fee floors of
1.0 and 0.1 sat/vB, and the script that records them. The library must match every one within 1e-9, and the server must
serve them over HTTP. `bitcoin-augur/tests/limits.rs` covers what is refused or withheld.

## The method

### Expected blocks
For a target and a confidence level, the largest k is used with `P(X >= k) >= confidence`, where X follows
a Poisson distribution with the target as its mean. Higher confidence means fewer blocks and so higher fees.

### Lowest fee rate that confirms
Block's version mines the expected blocks one by one over 1,001 buckets. This version makes one pass: a bucket is mined
when the weight that waits or arrives in it and above it fits in the expected blocks. Both choose the same bucket in
exact arithmetic, which is [proved](formal/README.md).

### Fee Rate Bucketing
- A fee rate belongs to bucket `round(ln(fee_rate) * 100)`, with ties going to the even bucket.
- Buckets end at 1000, or 22,026 sat/vB. Higher fee rates are counted in the last bucket. Nothing above 22,027 sat/vB is
  quoted.
- Snapshots on disk keep the buckets below the fee floor, so the floor can be changed later.

### Weight Units
- All weights are in Bitcoin weight units (4M per block)
- Conversion: 1 vByte = 4 weight units
- Block capacity: 4,000,000 weight units

## Coming from Kotlin

| Kotlin | Rust |
|---|---|
| `FeeEstimator(probabilities, targets, shortWindow, longWindow)` | `FeeEstimator::with_config(probabilities, targets, short_window, long_window)?` |
| `estimator.calculateEstimates(snapshots, 6.0)` | `estimator.calculate_estimates(&snapshots, Some(6.0))?` |
| `estimate.getFeeRate(6, 0.95)` | `estimate.get_fee_rate(6, 0.95)` |
| `java.time.Instant`, `java.time.Duration` | `jiff::Timestamp`, `std::time::Duration` |

A setting that can't be used is a `Result` error in place of an exception.
