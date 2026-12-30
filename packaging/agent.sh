#!/usr/bin/env bash
# Makes the files of the computer use agent from its program, which only Windows can build:
#   packaging/agent.sh <HKCUA.exe> [folder]
# The folder is agent-dist by default. The next build of the hub puts those files into the hub.
# With MINISIGN_KEY_FILE set, the program is signed too, so that agents can update themselves.
set -euo pipefail
program="$(realpath "${1:?the program HKCUA.exe}")"
cd "$(dirname "$0")/.."
out="$(realpath -m "${2:-agent-dist}")"
version="$(sed -n 's/^version = "\(.*\)"/\1/p' agent/Cargo.toml | head -1)"
command -v makensis >/dev/null || { echo "makensis is missing. Run: sudo apt install nsis" >&2; exit 1; }
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
mkdir -p "$out" "$work/zip"
rm -f "$out"/HKCUA* "$out/SHA256SUMS.txt" "$out/version.txt"
cp "$program" "$out/HKCUA.exe"
makensis -V2 "-DVERSION=$version" "-DPROGRAM=$out/HKCUA.exe" "-DOUT=$out/HKCUA-Setup-x64.exe" agent/installer/hkcua.nsi
cp "$program" "$work/zip/HKCUA.exe"
printf 'HKCUA keeps its settings in the folder HKCUA-data next to it as long as this file is here.\r\n' >"$work/zip/portable.txt"
(cd "$work/zip" && zip -q9 "$out/HKCUA-Portable-x64.zip" HKCUA.exe portable.txt)
(cd "$out" && sha256sum HKCUA.exe HKCUA-Setup-x64.exe HKCUA-Portable-x64.zip | tee SHA256SUMS.txt)
if [ -n "${MINISIGN_KEY_FILE:-}" ]; then
  # Agents compare the version in the signed comment, so an old program cannot stand in for a new one.
  printf '%s\n' "${MINISIGN_PASSWORD:-}" | minisign -S -s "$MINISIGN_KEY_FILE" -m "$out/HKCUA.exe" -t "HKCUA $version" >/dev/null
fi
echo "$version" >"$out/version.txt"
