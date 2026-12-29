#!/usr/bin/env bash
# Signs the programs in dist/ and writes latest.json, which hubs read to find updates.
#   scripts/sign-release.sh <minisign secret key file> <address where the files will be> [notes file]
# Make a key pair once with: minisign -G -p hkmcp.pub -s hkmcp.key
# The password of the key is read from MINISIGN_PASSWORD, or asked for.
set -euo pipefail
cd "$(dirname "$0")/.."
key="${1:?secret key file}" base="${2:?address of the files}" notes="${3:-/dev/null}"
version="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)"
cd dist
list='{}'
for pair in linux-x86_64=HKMCP-Hub-Linux-AMD64 linux-aarch64=HKMCP-Hub-Linux-ARM64 windows-x86_64=HKMCP-Hub-Windows-x64.exe macos-aarch64=HKMCP-Hub-macOS macos-x86_64=HKMCP-Hub-macOS; do
  platform="${pair%%=*}" file="${pair#*=}"
  [ -f "$file" ] || continue
  # The signed comment names the version and platform, so one file cannot stand in for another.
  if [ -n "${MINISIGN_PASSWORD+x}" ]; then
    printf '%s\n' "$MINISIGN_PASSWORD" | minisign -S -s "$key" -m "$file" -t "hkmcp-hub $version $platform" >/dev/null
  else
    minisign -S -s "$key" -m "$file" -t "hkmcp-hub $version $platform"
  fi
  list="$(jq --arg p "$platform" --arg u "${base%/}/$file" --rawfile s "$file.minisig" '.[$p] = {url: $u, signature: $s}' <<<"$list")"
done
jq -n --arg v "$version" --rawfile n "$notes" --arg d "$(date -u +%FT%TZ)" --argjson a "$list" '{version: $v, notes: $n, published_at: $d, assets: $a}' >latest.json
echo "Signed version $version. Upload dist/ to $base"
