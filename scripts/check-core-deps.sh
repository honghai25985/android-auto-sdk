#!/usr/bin/env bash
#
# Purpose:      Keep the protocol core free of dependencies (requirement I-04).
# Responsibilities: read the dependency tree of aa-core and judge it.
# Does not own: the manifests, or whether the core does I/O.
# Constraints:  runs inside this repository; needs a current Cargo.lock.
# Checks:       normal dependencies of aa-core, for every target and feature;
#               build and dev dependencies are not checked.
# Dependencies: bash, cargo.
# Usage:        sh scripts/check-core-deps.sh
# Returns:      0 if aa-core is alone in its tree, non-zero otherwise.

# Re-exec under bash: `sh` may be dash, which has no pipefail.
[ -n "${BASH_VERSION:-}" ] || exec bash "$0" "$@"

set -euo pipefail

cd "$(dirname "$0")/.."

# Assigned on its own so that a failing `cargo tree` fails the script. All
# targets and features, so that a conditional dependency cannot hide. Locked,
# so that the check never rewrites Cargo.lock.
tree="$(cargo tree --locked --package aa-core --edges normal --target all \
  --all-features --prefix none)"

# Pass only on exactly one line, the crate itself: anything else is a
# dependency or output this check does not understand.
if [[ "${tree}" != 'aa-core v'* || "${tree}" == *$'\n'* ]]; then
  printf 'aa-core must not depend on other crates (I-04):\n%s\n' "${tree}" >&2
  exit 1
fi
