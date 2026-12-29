#!/usr/bin/env bash
# Installs, uses and removes the program on a Mac.
# CHANGES THIS MACHINE and deletes HKMCP Hub data. Meant for a throwaway machine:
#   sudo packaging/test-install-macos.sh dist
set -euo pipefail
dist="$(cd "$1" && pwd)" data=/usr/local/var/hkmcp-hub
[ ! -e "$data" ] || { echo "$data exists. This test deletes it, so it stops here." >&2; exit 1; }
healthy() { for _ in $(seq 30); do curl -fsS http://127.0.0.1:8030/health >/dev/null 2>&1 && return 0; sleep 1; done; launchctl print system/hkmcp-hub; tail -30 "$data"/logs/* 2>/dev/null; return 1; }
service_pid() { launchctl print system/hkmcp-hub | awk '$1 == "pid" { print $3; exit }'; }
# As a browser would mark a download. The installed copy must start anyway.
xattr -w com.apple.quarantine "0083;00000000;Safari;" "$dist/HKMCP-Hub-macOS"
"$dist/install.sh"
healthy
test -s "$data/setup-token"
test "$(stat -f %Su:%Lp "$data")" = _hkmcp:700
test "$(ps -o user= -p "$(service_pid)" | tr -d ' ')" = _hkmcp
hkmcp-hub status
echo "== Crash"
before="$(service_pid)"
kill -9 "$before"
sleep 5
healthy
test "$(service_pid)" != "$before"
echo "== Stop, start, restart"
hkmcp-hub stop
! curl -fsS http://127.0.0.1:8030/health 2>/dev/null || exit 1
hkmcp-hub start && healthy
hkmcp-hub restart && healthy
echo "== Backup and restore"
password="$(openssl rand -hex 12)"
curl -fsS -H 'content-type: application/json' http://127.0.0.1:8030/api/v1/auth/setup \
  -d "{\"token\":\"$(cat "$data/setup-token")\",\"username\":\"tester\",\"password\":\"$password\"}" >/dev/null
hkmcp-hub backup --output /tmp/hub-test.hkbak
hkmcp-hub restore /tmp/hub-test.hkbak
healthy
echo "== Install over it, as an update does"
"$dist/install.sh"
healthy
echo "== Remove"
hkmcp-hub uninstall
test -d "$data" && test ! -e /usr/local/bin/hkmcp-hub
"$dist/install.sh" && healthy
"$dist/uninstall.sh" --purge
test ! -e "$data" && test ! -e /Library/LaunchDaemons/hkmcp-hub.plist
! dscl . -read /Users/_hkmcp >/dev/null 2>&1 || exit 1
echo "== All passed"
