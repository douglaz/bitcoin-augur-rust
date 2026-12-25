# Recorded answers

`answers-0.3.3.tsv` holds what Block's published Augur 0.3.3 answers for the 400 mempool histories
in `scenarios.rs`, at fee floors of 1.0 and 0.1 sat/vB. A `-` means it gives no quote.
`cargo test --test reference` compares this library with them, without Java or a network.

After changing `scenarios.rs`, run `regenerate.sh` in the dev shell. It downloads the jars from Maven
Central, checks their pinned SHA-256, and runs `Reference.java`. `regenerate.sh --check` compares a
fresh run with the committed file and changes nothing.

Custom targets stop at 144 blocks because this library refuses longer ones.
