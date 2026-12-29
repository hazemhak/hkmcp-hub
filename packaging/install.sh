#!/usr/bin/env bash
# Installs HKMCP Hub as a system service on Linux and macOS.
#   sudo ./install.sh                     uses the program next to this script
#   sudo ./install.sh --file ./program    uses another file
#   sudo ./install.sh --url https://...   downloads it and SHA256SUMS from that folder
set -euo pipefail
file="" url=""
while [ $# -gt 0 ]; do
  case "$1" in
    --file) file="${2:?--file needs a path}"; shift 2 ;;
    --url) url="${2:?--url needs an address}"; shift 2 ;;
    *) sed -n '2,5p' "$0" >&2; exit 2 ;;
  esac
done
[ "$(id -u)" = 0 ] || { echo "Run this with sudo." >&2; exit 1; }
case "$(uname -s)-$(uname -m)" in
  Darwin-*) name=HKMCP-Hub-macOS ;;
  Linux-x86_64) name=HKMCP-Hub-Linux-AMD64 ;;
  Linux-aarch64) name=HKMCP-Hub-Linux-ARM64 ;;
  *) echo "There is no HKMCP Hub program for $(uname -s) on $(uname -m)." >&2; exit 1 ;;
esac
checksum() { if command -v sha256sum >/dev/null; then sha256sum "$1"; else shasum -a 256 "$1"; fi | cut -d' ' -f1; }
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
# Not in /tmp, because many servers do not allow programs to run from there.
mkdir -p /usr/local/lib
tmp="$(mktemp -d /usr/local/lib/hkmcp-install.XXXXXX)"
trap 'rm -rf "$tmp"' EXIT
sums=""
if [ -n "$url" ]; then
  case "$url" in https://*) ;; *) echo "The address must start with https://" >&2; exit 1 ;; esac
  curl -fL --proto '=https' -o "$tmp/$name" "${url%/}/$name"
  curl -fsSL --proto '=https' -o "$tmp/SHA256SUMS" "${url%/}/SHA256SUMS"
  file="$tmp/$name" sums="$tmp/SHA256SUMS"
elif [ -z "$file" ]; then
  file="$here/$name"
  [ -f "$here/SHA256SUMS" ] && sums="$here/SHA256SUMS"
fi
[ -f "$file" ] || { echo "$file was not found. Put $name next to this script, or use --file or --url." >&2; exit 1; }
if [ -n "$sums" ]; then
  want="$(awk -v n="$name" '$2 == n || $2 == "*" n { print $1 }' "$sums")"
  [ -n "$want" ] && [ "$want" = "$(checksum "$file")" ] || { echo "The checksum of $name is wrong. Nothing was installed." >&2; exit 1; }
  echo "Checksum is right."
fi
[ "$file" -ef "$tmp/$name" ] || cp "$file" "$tmp/$name"
chmod 755 "$tmp/$name"
"$tmp/$name" install
