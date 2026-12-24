#!/usr/bin/env bash
#
# Purpose:      Run every quality gate; stop at the first failure.
# Gates:        secret scan and its test, format, lint, docs, tests,
#               traceability matrix up to date, core dependency rule.
# Dependencies: bash, git, cargo with clippy and rustfmt (rust-toolchain.toml).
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
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps --document-private-items
cargo test --workspace
bash scripts/check-core-deps.sh
cargo xtask trace --check
