# Development

`nix develop` opens a shell with every tool the checks need, in the versions pinned by `flake.lock`. It also turns on the Git
hooks in `.githooks`: format before a commit, format and lints before a push. Code follows [the conventions](../CONVENTIONS.md).

## Checks

[`checks.yml`](../.github/workflows/checks.yml) runs these on every pull request and on master, and the advisories every week:

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked      # also with TZ=America/Sao_Paulo and TZ=Asia/Tokyo
cargo audit
cargo deny check
formal/check.sh                      # the proofs, and the model against the recorded answers
nix build .#bitcoin-augur-server     # fails unless the binary is static
./result/bin/bitcoin-augur-server --version
```

## What the tests compare with

- [`bitcoin-augur/tests/reference`](../bitcoin-augur/tests/reference/README.md): recorded answers of Block's published jar. The
  library must give the same quotes, and the server must serve them. `regenerate.sh --check` asks the jar again.
- [`formal`](../formal/README.md): the same rules in Lean, compared with the same answers.
- `bitcoin-augur/tests/limits.rs`: what the library refuses, and that no input makes it panic.
- `bitcoin-augur-server/tests`: the HTTP API, a node or a disk that fails, and the built program.

## Are the tests good enough?

[`cargo-mutants`](https://mutants.rs) plants small faults and lists those that no test notices. It is not in the dev shell:

```sh
nix shell nixpkgs#cargo-mutants -c nix develop -c cargo mutants -j 4
```

## Speed

`cargo bench` measures the library. There are no recorded results to compare with.
