# A proved definition of a quote

The fee rules of Block's Augur 0.3.3, written in [Lean](https://lean-lang.org) in exact fractions and modelled from
Block's Kotlin source. A machine has checked the proofs, and a program built from the same definitions gives the
[recorded answers](../bitcoin-augur/tests/reference/README.md) of Block's jar: 400 histories at two fee floors, 33,000
quotes, no differences beyond 1e-9.

- [`Augur/Model.lean`](Augur/Model.lean): the rules, from bucketed snapshots to quotes, and the 55 expected block counts.
- [`Augur/Theorems.lean`](Augur/Theorems.lean): what is proved, each with one line of plain explanation. `Simulation.lean`,
  `Quote.lean` and `Snapshots.lean` hold the steps.
- [`Augur/Decimal.lean`](Augur/Decimal.lean): logarithms, exponentials and Poisson sums. **Not proved.**
- [`Main.lean`](Main.lean): reads histories and prints or compares quotes. Not proved.

## What is proved

- Mining block by block gives the same level as one comparison: a level fits when the weight waiting at or above it, plus
  what arrives there, is no more than the expected blocks hold. This carries through to every quote.
- The level chosen for one inflow is the cheapest that fits, and there is none exactly when none fits.
- More confidence never gives a lower quote for waits up to 288 blocks, so also up to 144. The blend of the 30-minute and
  the 24-hour level is an average, with a weight from 0 to 1, exactly for waits from 0 to 288 blocks.
- After the final step a longer wait never costs more.
- There is no quote without a whole second between snapshots of the same height in the last 30 minutes, summed over the
  heights.
- More transactions in the latest snapshot never lower a quote, for waits up to 288 blocks.

## What is false

Each has a proved counterexample.

- Without the final step, a longer wait can cost more. With it, a quote can be at a level that does not fit its own wait.
- A full quote is not always a level that fits. When no level fits the 30-minute inflow but one fits the 24-hour inflow,
  the blend counts "none" as bucket 1001 and can still quote. The Rust library gives no quote there, or the one of a shorter wait. `augur withheld` lists
  these cases in the recorded histories, and the library's tests use the list.
- Beyond 288 blocks more confidence can cost less. The counterexample is at 320 blocks.
- More transactions in an earlier snapshot can lower a quote, because less then seems to have arrived since.

## What is assumed

- The model says what Block's code means. It was written from the source and compared with the recorded answers, which is
  evidence and not a proof.
- The 55 counts are inputs. The program checks them with a floating point sum.
- Lean's kernel and compiler, and Lean's three standard axioms: `propext`, `Classical.choice` and `Quot.sound`. The build
  prints the axioms of every theorem and fails on any other.

## What is not covered

- Rounding in Block's or this repository's floating point code, and the Rust code itself. Only the comparison covers them.
- Waits in which no block is expected. Block answers bucket 0 there. No default wait is like that.
- Whether quotes are good in practice. The rules assume steady arrivals and Poisson blocks.

## How to run it

In the dev shell (`nix develop`), `lake build` here checks every proof and builds the program. No other library is needed.
`./check.sh` does everything: it searches for banned terms, builds, compares with the recorded answers, and shows that the
comparison notices a changed blend, buffer or final step.

Outside the dev shell both need Lean 4.35, and `check.sh` needs `cargo`.

```sh
SCENARIOS=/tmp/scenarios.tsv cargo test -p bitcoin-augur --test reference -- --ignored write_scenarios
formal/.lake/build/bin/augur quote /tmp/scenarios.tsv
```
