#!/usr/bin/env bash
# Writes the signing key from MINISIGN_KEY to a file that only this account can read.
#   scripts/signing-key-file.sh <file>
# minisign wants a comment above the key. People often copy only the key itself, so the comment is always a new one.
set -euo pipefail
umask 077
{
  echo "untrusted comment: minisign encrypted secret key"
  printf '%s\n' "$MINISIGN_KEY" | tr -d '\r' | sed 's/^[[:space:]]*//; s/[[:space:]]*$//' | grep -v -e '^untrusted comment:' -e '^$'
} >"${1:?file}"
