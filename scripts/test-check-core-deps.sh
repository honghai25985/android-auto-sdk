#!/usr/bin/env bash
#
# Purpose:      Prove that check-core-deps.sh refuses an unlisted dependency.
# Responsibilities: run the check against a fake cargo tree.
# Does not own: the real dependency tree.
# Dependencies: bash, check-core-deps.sh.
# Usage:        bash scripts/test-check-core-deps.sh
# Returns:      0 when the check accepts and refuses as expected.

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
WORK_DIR="$(mktemp -d)"
readonly SCRIPT_DIR WORK_DIR
trap 'rm -rf "${WORK_DIR}"' EXIT
# A cargo that prints FAKE_DIRECT for the one-level tree, else FAKE_TREE.
cat >"${WORK_DIR}/cargo" <<'FAKE'
#!/bin/sh
case "$*" in
  *--depth*) printf '%s\n' "$FAKE_DIRECT" ;;
  *) printf '%s\n' "$FAKE_TREE" ;;
esac
FAKE
chmod +x "${WORK_DIR}/cargo"
readonly DIRECT=$'aa-core v0.2.0 (/x)\nprost v0.14.6'

#######################################
# Run the check against a tree.
# Globals:   SCRIPT_DIR, WORK_DIR, DIRECT
# Arguments: the lines of the whole tree; those of the one-level tree.
# Outputs:   none.
# Returns:   the status of the check.
#######################################
check() {
  FAKE_TREE="$1" FAKE_DIRECT="${2:-${DIRECT}}" PATH="${WORK_DIR}:${PATH}" \
    bash "${SCRIPT_DIR}/check-core-deps.sh" >/dev/null 2>&1
}

check $'aa-core v0.2.0 (/x)\nprost v0.14.6\nsyn v2.0.0 (*)' || {
  echo 'test-check-core-deps: an allowed tree failed' >&2
  exit 1
}
for tree in $'aa-core v0.2.0\ntokio v1.0.0' $'aa-core v0.2.0\nsyn-extra v1.0.0' ''; do
  if check "${tree}"; then
    echo "test-check-core-deps: accepted: ${tree}" >&2
    exit 1
  fi
done
# An allowed crate is still refused as a direct dependency.
if check $'aa-core v0.2.0\nprost v0.14.6\nsyn v2.0.0' \
  $'aa-core v0.2.0\nprost v0.14.6\nsyn v2.0.0'; then
  echo 'test-check-core-deps: accepted a direct dependency besides prost' >&2
  exit 1
fi
echo 'test-check-core-deps: PASS'
