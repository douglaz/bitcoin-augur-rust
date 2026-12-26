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
scripts/test-node-memory.py result/bin/bitcoin-augur-server   # needs bitcoind: collecting must not make its memory climb
nix build .#docker -o result-image   # the container image
scripts/test-image.sh result-image   # needs docker: runs it locked down, and fails if it holds more than the server
```

## What the tests compare with

- [`bitcoin-augur/tests/reference`](../bitcoin-augur/tests/reference/README.md): recorded answers of Block's published jar. The
  library must give the same quotes, and the server must serve them. `regenerate.sh --check` asks the jar again.
- [`formal`](../formal/README.md): the same rules in Lean, compared with the same answers.
- `bitcoin-augur/tests/limits.rs`: what the library refuses, and that no input makes it panic.
- `scripts/test-node-memory.py`: the built server against a real node with a full mempool.
- `bitcoin-augur-server/tests`: the HTTP API, a node or a disk that fails, and the built program.

## Are the tests good enough?

[`cargo-mutants`](https://mutants.rs) plants small faults and lists those that no test notices. It is not in the dev shell:

```sh
nix shell nixpkgs#cargo-mutants -c nix develop -c cargo mutants -j 4
```

## Speed

`cargo bench` measures the library. There are no recorded results to compare with.

## A release

1. Set the new version in `Cargo.toml`, `README.md` and `docs/container.md`. `cargo check` puts it in `Cargo.lock`. Add its entry
   to `CHANGELOG.md`, with a heading such as `## 0.1.1`. The entry becomes the release notes, where GitHub keeps line breaks and
   has no folder, so write each paragraph in one line and links in full.
2. Merge that to master and wait until its checks pass.
3. Push the tag, `v` and the version, on that commit. This publishes.

[`release.yml`](../.github/workflows/release.yml) then runs all checks again, builds and tests the binary and the image, and only after that
pushes the image and creates the release. It publishes nothing when the tag is not the version, the commit is not on master or a
check fails.
When publishing itself fails half-way, run the failed job again. If a draft of the release is left, delete it. A version that has a
release is never published again, and neither is one older than the newest release.

`nix build .#bitcoin-augur-server --rebuild` builds the binary a second time and fails if it is not the same.
