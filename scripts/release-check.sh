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

# Q-03: an explicit --target keeps the sanitizer out of build scripts and
# procedural macros. Doc tests are compiled by rustdoc, which needs the flag too.
RUSTFLAGS="-Zsanitizer=address" RUSTDOCFLAGS="-Zsanitizer=address" \
  cargo +nightly test --workspace --locked --target x86_64-unknown-linux-gnu

for target in engine_receive wire_decode; do
  cargo +nightly fuzz run "${target}" -- "-max_total_time=${FUZZ_SECONDS}"
done

# Q-05: every dependency with its license.
cargo deny list
cargo deny --manifest-path fuzz/Cargo.toml list

# I-01: compare the public API with the latest release, by version order. A tag
# with `-` is a pre-release, which is not a baseline.
# shortcut: a missing tag only skips the check, because the first tag is made
# after the M1 sign-off; fail here once v0.1.0 exists.
# shortcut: crates that the baseline does not have are excluded by name; drop
# each --exclude once a release tag holds the crate.
tag="$(git tag --list 'v*' --sort=-version:refname | sed '/-/d')"
tag="${tag%%$'\n'*}"
if [[ -z "${tag}" ]]; then
  echo "semver check skipped: no tag"
else
  # A baseline copy left by an earlier run makes the package name ambiguous if
  # target/ is not ignored.
  rm -rf target/semver-checks
  cargo semver-checks --workspace --exclude aa-tls --exclude aa-fake-phone --exclude aa-adapter-gstreamer \
    --exclude aa-runtime \
    --baseline-rev "${tag}"
fi
