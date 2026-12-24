#!/usr/bin/env bash
#
# Purpose:      Fail if a credential is tracked by git.
# Responsibilities: scan tracked file names and contents and report findings.
# Does not own: removing a finding, or what git ignores.
# Constraints:  needs a git work tree.
# Checks:       key and certificate file names, and private key or certificate
#               blocks, in both the index and the work tree of tracked files.
# Not checked:  untracked files and past commits.
# Dependencies: bash, git.
# Usage:        sh scripts/check-secrets.sh   (inside a git repository)
# Returns:      0 when clean, 1 on a finding, git's status on a git error.

# Re-exec under bash: `sh` may be dash, which has no pipefail.
[ -n "${BASH_VERSION:-}" ] || exec bash "$0" "$@"

set -euo pipefail

# PEM armor of a certificate or any private key type (RSA, EC, ENCRYPTED, ...).
readonly PEM_BLOCK='BEGIN [A-Z0-9 ]*(PRIVATE KEY|CERTIFICATE)'

root="$(git rev-parse --show-toplevel)"
cd "${root}"

names="$(git ls-files -- ':(icase)*.pem' ':(icase)*.key' ':(icase)*.crt' \
  ':(icase)*.p12' ':(icase)*.pk8' ':(icase)*.der' ':(icase)*.cer' \
  ':(icase)*.pfx' ':(icase)*.jks')"
findings="${names}"

for scan in --cached --no-cached; do
  args=(-l -E -e "${PEM_BLOCK}")
  [[ "${scan}" == --cached ]] && args=(--cached "${args[@]}")
  status=0
  matches="$(git grep "${args[@]}")" || status=$?
  # git grep returns 1 for "no match"; anything higher is a real error.
  ((status <= 1)) || exit "${status}"
  findings+="${matches:+$'\n'${matches}}"
done

if [[ -n "${findings}" ]]; then
  printf 'check-secrets: tracked credentials:\n%s\n' "${findings}" >&2
  exit 1
fi
