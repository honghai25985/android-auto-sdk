#!/usr/bin/env bash
#
# Purpose:      Compare the public API with the latest release (requirement
#               I-01).
# Responsibilities: choose the baseline tag and the crates it can compare.
# Does not own: creating tags, or the comparison (cargo-semver-checks).
# Constraints:  runs inside this repository, with its release tags fetched.
# Dependencies: bash, git, sed, grep, cargo with cargo-semver-checks.
# Outputs:      each crate that is left out, to stdout.
# Usage:        sh scripts/check-api.sh
# Returns:      0 if no change needs a higher version, non-zero otherwise or
#               if there is no release tag.

# Re-exec under bash: `sh` may be dash, which has no pipefail.
[ -n "${BASH_VERSION:-}" ] || exec bash "$0" "$@"

set -euo pipefail

cd "$(dirname "$0")/.."

# By version order. A tag with `-` is a pre-release, which is not a baseline.
tag="$(git tag --list 'v*' --sort=-version:refname | sed '/-/d')"
tag="${tag%%$'\n'*}"
if [[ -z "${tag}" ]]; then
  echo "check-api: no release tag to compare with; fetch the tags" >&2
  exit 1
fi

# Each directory under crates/ has the name of its package. One that the
# release has and the tree does not was removed or renamed: that breaks users,
# so someone has to decide.
released="$(git ls-tree --name-only "${tag}" crates/)"
for crate in ${released}; do
  if [[ ! -f "${crate}/Cargo.toml" ]]; then
    echo "check-api: ${crate} of ${tag} is gone" >&2
    exit 1
  fi
done

# A crate that the release does not have has no API to compare with.
excluded=()
for manifest in crates/*/Cargo.toml; do
  crate="${manifest%/Cargo.toml}"
  if ! grep -qxF "${crate}" <<<"${released}"; then
    echo "check-api: ${crate} is new since ${tag}; not compared"
    excluded+=(--exclude "${crate##*/}")
  fi
done

# A baseline copy left by an earlier run makes the package name ambiguous if
# target/ is not ignored.
rm -rf target/semver-checks
cargo semver-checks --workspace "${excluded[@]}" --baseline-rev "${tag}"
