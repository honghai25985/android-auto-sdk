#!/usr/bin/env bash
#
# Purpose:      Keep the protocol core portable (requirement I-04).
# Responsibilities: read the dependency tree of aa-core and judge it.
# Does not own: the manifests, or whether the core does I/O.
# Constraints:  runs inside this repository; needs a current Cargo.lock.
# Checks:       normal dependencies of aa-core, for every target and feature;
#               build and dev dependencies are not checked.
# Dependencies: bash, cargo, awk, sort.
# Usage:        sh scripts/check-core-deps.sh
# Returns:      0 if the tree holds only listed crates and prost is the only
#               direct dependency, non-zero otherwise.

# Re-exec under bash: `sh` may be dash, which has no pipefail.
[ -n "${BASH_VERSION:-}" ] || exec bash "$0" "$@"

set -euo pipefail

cd "$(dirname "$0")/.."

# Assigned on its own so that a failing `cargo tree` fails the script. All
# targets and features, so that a conditional dependency cannot hide. Locked,
# so that the check never rewrites Cargo.lock.
tree="$(cargo tree --locked --package aa-core --edges normal --target all \
  --all-features --prefix none)"

# prost and what it needs; anything else, or output this check does not
# understand, fails.
readonly ALLOWED=' anyhow bytes either itertools proc-macro2 prost
  prost-derive quote syn unicode-ident '

if [[ "${tree}" != 'aa-core v'* ]]; then
  printf 'unexpected cargo tree output:\n%s\n' "${tree}" >&2
  exit 1
fi
unlisted=''
while read -r name _; do
  [[ "${name}" == aa-core || "${ALLOWED}" =~ [[:space:]]"${name}"[[:space:]] ]] ||
    unlisted+=" ${name}"
done <<<"${tree}"
if [[ -n "${unlisted}" ]]; then
  printf 'aa-core may depend on prost only (I-04), found:%s\n' "${unlisted}" >&2
  exit 1
fi

# The crates that prost needs must not be used by the core itself.
direct="$(cargo tree --locked --package aa-core --edges normal --target all \
  --all-features --prefix none --depth 1)"
if [[ "$(awk '{print $1}' <<<"${direct}" | sort)" != $'aa-core\nprost' ]]; then
  printf 'aa-core may depend directly on prost only (I-04):\n%s\n' "${direct}" >&2
  exit 1
fi
