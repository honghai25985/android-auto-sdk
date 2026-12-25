#!/usr/bin/env bash
#
# Purpose:      Run every quality gate; stop at the first failure.
# Responsibilities: order the gates and pass on the first failure.
# Does not own: the rules of each gate, the slower release checks
#               (release-check.sh) or installing tools.
# Gates:        secret scan and its test, format, lint, docs, tests,
#               traceability matrix up to date, core dependency rule, ARM64
#               cross-build, offline build, dependency licenses and sources,
#               and the test of the API check.
# Dependencies: bash, git, cargo with clippy, rustfmt and the ARM64 target
#               (rust-toolchain.toml), aarch64-linux-gnu-gcc, a C++ compiler (to lint
#               fuzz/), cargo-deny,
#               pkg-config, the GStreamer 1.22 development packages and, for
#               the tests, its base, bad and libav plugins.
# Constraints:  `cargo fetch` and the first build may need the network.
# Usage:        sh scripts/ci.sh
# Returns:      0 when all gates pass.

# Re-exec under bash: `sh` may be dash, which has no pipefail.
[ -n "${BASH_VERSION:-}" ] || exec bash "$0" "$@"

set -euo pipefail

cd "$(dirname "$0")/.."

# Warnings fail every build step, not only clippy and rustdoc.
export RUSTFLAGS="-D warnings"

bash scripts/test-check-secrets.sh
bash scripts/check-secrets.sh
# P-12: fail on a Cargo.lock that does not match its manifest. This comes first,
# because later cargo commands would silently rewrite it. It also downloads the
# dependencies of the offline build below.
cargo fetch --locked
cargo fetch --locked --manifest-path fuzz/Cargo.toml
cargo fmt --all --check
cargo fmt --manifest-path fuzz/Cargo.toml --check
# The host gates include every feature, so that the GStreamer adapter is
# checked; the ARM64 build below has none and needs no GStreamer.
cargo clippy --workspace --all-targets --all-features -- -D warnings
# fuzz/ is a workspace of its own, which the line above does not reach.
cargo clippy --manifest-path fuzz/Cargo.toml --all-targets --locked -- -D warnings
RUSTDOCFLAGS="-D warnings" cargo doc --workspace --all-features --no-deps --document-private-items
cargo test --workspace --all-features
bash scripts/test-check-api.sh
bash scripts/test-check-core-deps.sh
bash scripts/check-core-deps.sh
cargo xtask trace --check
# I-03: ARM64 cross-build; the linker is set in .cargo/config.toml.
cargo build --workspace --locked --target aarch64-unknown-linux-gnu
# P-12: after the fetch above, the build must need neither the network nor a
# change to Cargo.lock. +1.94 is the minimum Rust version; keep it equal to
# rust-version in Cargo.toml.
cargo +1.94 build --workspace --all-features --offline --locked
# P-11: fuzz/ is a separate workspace with its own dependencies.
cargo deny --all-features check licenses sources
cargo deny --manifest-path fuzz/Cargo.toml check \
  licenses sources
