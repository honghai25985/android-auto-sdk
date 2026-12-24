#!/usr/bin/env bash
#
# Purpose:      Test check-secrets.sh against a throwaway git repository.
# Responsibilities: build the cases and compare the results with expectations.
# Does not own: the check itself, or the repository of the project.
# Constraints:  writes only to a temporary directory, which it removes.
# Covers:       a clean tree passes; a tracked key file, a private key block
#               (staged or unstaged) and a certificate block each fail.
# Dependencies: bash, git, mktemp.
# Usage:        sh scripts/test-check-secrets.sh

# Re-exec under bash: `sh` may be dash, which has no pipefail.
[ -n "${BASH_VERSION:-}" ] || exec bash "$0" "$@"

set -euo pipefail

script_dir="$(cd "$(dirname "$0")" && pwd)"
readonly CHECK="${script_dir}/check-secrets.sh"
REPO="$(mktemp -d)"
readonly REPO
trap 'rm -rf "${REPO}"' EXIT

#######################################
# Fails the test unless the check ends as expected.
# Globals:   CHECK
# Arguments: $1 - "pass" or "fail"; $2 - case name.
# Outputs:   The failing case on stderr.
# Returns:   Exits 1 on a mismatch.
#######################################
expect() {
  local actual=pass
  bash "${CHECK}" >/dev/null 2>&1 || actual=fail
  if [[ "${actual}" != "$1" ]]; then
    echo "FAIL: $2: expected $1, got ${actual}" >&2
    exit 1
  fi
}

cd "${REPO}"
git init -q

echo hello >a.txt
git add a.txt
expect pass "only a.txt tracked"

echo dummy >a.pem
# Forced, because an ignore rule of the developer may list the file.
git add -f a.pem
expect fail "tracked a.pem"
git rm -q -f a.pem

# Built at run time so that this file does not match the check.
marker="PRIVATE KEY"
echo "-----BEGIN ${marker}-----" >b.txt
git add b.txt
expect fail "private key block in b.txt"

# The index is what gets committed, even if the work tree was cleaned since.
echo clean >b.txt
expect fail "private key block staged only"

git rm -q -f b.txt

marker="CERTIFICATE"
echo "-----BEGIN ${marker}-----" >c.txt
git add c.txt
expect fail "certificate block in c.txt"
git rm -q -f c.txt

marker="PRIVATE KEY"
echo "-----BEGIN ${marker}-----" >a.txt
expect fail "private key block as an unstaged edit"
git checkout -q -- a.txt

echo dummy >A.PEM
git add -f A.PEM
expect fail "tracked A.PEM"
git rm -q -f A.PEM

for name in a.der a.cer a.pfx a.jks A.DER; do
  echo dummy >"${name}"
  git add -f "${name}"
  expect fail "tracked ${name}"
  git rm -q -f "${name}"
done

expect pass "clean again"

echo "test-check-secrets: PASS"
