#!/usr/bin/env bash
#
# Purpose:      Run the slower gates of a milestone or release; stop at the first
#               failure.
# Responsibilities: order the checks and pass on the first failure.
# Does not own: installing tools, creating tags or checks on real hardware.
# Gates:        all of ci.sh, tests under AddressSanitizer (with leak
#               detection), a fuzz run of each target, the dependency license
#               list, semantic versioning against the latest release tag.
# Dependencies: those of ci.sh, a nightly toolchain, cargo-fuzz,
#               cargo-semver-checks.
# Constraints:  Linux x86_64 only.
# Usage:        sh scripts/release-check.sh
# Returns:      0 when all gates pass.

# Re-exec under bash: `sh` may be dash, which has no pipefail.
[ -n "${BASH_VERSION:-}" ] || exec bash "$0" "$@"

set -euo pipefail

cd "$(dirname "$0")/.."

# Length of each fuzz run in seconds: a smoke test, not a fuzzing campaign.
readonly FUZZ_SECONDS=60

bash scripts/ci.sh

# P-10: an explicit --target keeps the sanitizer out of build scripts and
# procedural macros. Doc tests are compiled by rustdoc, which needs the flag too.
RUSTFLAGS="-Zsanitizer=address" RUSTDOCFLAGS="-Zsanitizer=address" \
  cargo +nightly test --workspace --locked --target x86_64-unknown-linux-gnu

for target in engine_receive wire_decode; do
  cargo +nightly fuzz run "${target}" -- "-max_total_time=${FUZZ_SECONDS}"
done

# P-11: every dependency with its license.
cargo deny list
cargo deny --manifest-path fuzz/Cargo.toml list

bash scripts/check-api.sh
