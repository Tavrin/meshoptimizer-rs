# Contributing

Bug reports and pull requests are welcome. For security issues, use
[SECURITY.md](SECURITY.md).

Rust 1.88 is the minimum supported version. CI requires:

```sh
cargo fmt --check
cargo clippy --locked --all-targets --all-features -- -D warnings
cargo test --locked --all-features
cargo test --locked --no-default-features
cargo build --locked --no-default-features
cargo build --locked --target wasm32-unknown-unknown --no-default-features
RUSTDOCFLAGS="-D warnings" cargo doc --locked --no-deps --all-features
```

Every public item needs rustdoc. Unsafe code is restricted to the private
`codec::simd` module and its audited blocks in
[SAFETY.md](src/codec/simd/SAFETY.md). The no-default-features build forbids it;
run `parity/check-unsafe-boundary.sh` for both source and package checks.
Non-test code must not call `unwrap`, `expect`, or panic. All crate-controlled
heap allocations and size arithmetic must remain fallible and accounted for.
Add focused tests for changed behavior. Algorithm output evidence belongs in
the unpublished differential harness, not duplicated golden unit tests.

For numerical changes, run the corpus and sweep in
[parity/README.md](parity/README.md), preserving exact equality and the pinned
reference. Include source identities, retained failing inputs and raw
benchmark samples where relevant. Explicitly distinguish job evidence from
complete release or consumer acceptance.

Commits must be signed off under the
[Developer Certificate of Origin](https://developercertificate.org/), using
`git commit -s`. Contributions are licensed under the MIT terms in [LICENSE](LICENSE).

## Consumer checks

After `cargo fetch --locked`, run `python3 parity/check-consumer.py` with
Python 3.11 or newer. It builds rustdoc locally, verifies the README feature
table and guide links, then compiles and runs the three quick starts from a
temporary external package with default features on and off. CI supplies the
existing all-feature rustdoc output with `--doc-root target/doc`.

For the release comparison use `python3 parity/check-consumer.py --compare-021`
in a checkout with the v0.2.1 Git objects and the installed
`wasm32-unknown-unknown` target. This checks the same EXT buffer view API on
both versions, compares both native decodes with independent expected bytes,
prints the compiler and declared minimum versions, and reports stripped wasm
consumer size using identical settings and the same compressed bytes. The wasm
build retains the decoder but does not execute it. It measures the entire
consumer including its embedded fixture. It does not estimate other applications'
binary sizes. Use `--native-only` for a partial check without the wasm target.
