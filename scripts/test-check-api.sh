#!/usr/bin/env bash
#
# Purpose:      Prove that check-api.sh fails without a release tag or with a
#               released crate gone, and leaves out only new crates.
# Responsibilities: run a copy of the check in a stand-in checkout, against a
#               fake git and cargo.
# Does not own: the real API comparison.
# Dependencies: bash, check-api.sh.
# Usage:        bash scripts/test-check-api.sh
# Returns:      0 when the check behaves as expected.

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
WORK_DIR="$(mktemp -d)"
readonly SCRIPT_DIR WORK_DIR
trap 'rm -rf "${WORK_DIR}"' EXIT
# A checkout of two crates, one of them newer than the release.
mkdir -p "${WORK_DIR}/scripts" "${WORK_DIR}"/crates/{old,new}
cp "${SCRIPT_DIR}/check-api.sh" "${WORK_DIR}/scripts/"
touch "${WORK_DIR}"/crates/{old,new}/Cargo.toml
# A git whose tags are FAKE_TAGS, listed newest first only when asked to sort
# by version, and whose releases hold the crates FAKE_HELD.
cat >"${WORK_DIR}/git" <<'FAKE'
#!/bin/sh
case "$1" in
  tag)
    case "$*" in
      *--sort=-version:refname*) printf '%s\n' $FAKE_TAGS | sort -rV ;;
      *) printf '%s\n' $FAKE_TAGS ;;
    esac
    ;;
  ls-tree) for crate in $FAKE_HELD; do echo "crates/$crate"; done ;;
esac
FAKE
# A cargo that records what it was asked to do.
cat >"${WORK_DIR}/cargo" <<'FAKE'
#!/bin/sh
echo "$*" >"$FAKE_LOG"
FAKE
chmod +x "${WORK_DIR}/git" "${WORK_DIR}/cargo"

#######################################
# Run the check with a set of tags.
# Globals:   WORK_DIR
# Arguments: the tags; the crates of the release. Both separated by spaces.
# Outputs:   none; the cargo call goes to WORK_DIR/log.
# Returns:   the status of the check.
#######################################
check() {
  rm -f "${WORK_DIR}/log"
  FAKE_TAGS="$1" FAKE_HELD="${2-old}" FAKE_LOG="${WORK_DIR}/log" \
    PATH="${WORK_DIR}:${PATH}" bash "${WORK_DIR}/scripts/check-api.sh" >/dev/null 2>&1
}

#######################################
# Report a failed expectation and stop.
# Arguments: what went wrong.
# Outputs:   the message to stderr.
#######################################
fail() {
  echo "test-check-api: $1" >&2
  exit 1
}

for tags in '' 'v0.2.0-rc1'; do
  if check "${tags}"; then
    fail "passed without a release tag: '${tags}'"
  fi
  [[ ! -e "${WORK_DIR}/log" ]] || fail 'compared without a release tag'
done
check 'v0.1.0 v0.10.0 v0.9.0 v1.0.0-rc1' || fail 'failed with release tags'
log="$(<"${WORK_DIR}/log")"
[[ "${log}" == *'--baseline-rev v0.10.0'* ]] || fail "wrong baseline: ${log}"
[[ "${log}" == *'--exclude new'* ]] || fail "new crate compared: ${log}"
[[ "${log}" != *'--exclude old'* ]] || fail "released crate left out: ${log}"
if check 'v0.1.0' 'old gone'; then
  fail 'passed with a released crate gone'
fi
echo 'test-check-api: PASS'
