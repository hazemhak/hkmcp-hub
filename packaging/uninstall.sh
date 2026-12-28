#!/usr/bin/env bash
# Removes HKMCP Hub.
#   sudo ./uninstall.sh           keeps the data in /var/lib/hkmcp-hub
#   sudo ./uninstall.sh --purge   deletes the data too
set -euo pipefail
[ "$(id -u)" = 0 ] || { echo "Run this with sudo." >&2; exit 1; }
if dpkg -s hkmcp-hub >/dev/null 2>&1; then
  if [ "${1:-}" = --purge ]; then exec apt-get purge -y hkmcp-hub; else exec apt-get remove -y hkmcp-hub; fi
fi
command -v hkmcp-hub >/dev/null || { echo "HKMCP Hub is not installed." >&2; exit 1; }
exec hkmcp-hub uninstall "$@"
