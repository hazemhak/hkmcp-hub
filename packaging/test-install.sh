#!/usr/bin/env bash
# Installs, uses and removes the .deb and the plain program on a machine with systemd.
# CHANGES THIS MACHINE and deletes HKMCP Hub data. Meant for a throwaway machine:
#   sudo packaging/test-install.sh dist AMD64
set -euo pipefail
dist="$(cd "$1" && pwd)" name="HKMCP-Hub-Linux-$2"
[ ! -e /var/lib/hkmcp-hub ] || { echo "/var/lib/hkmcp-hub exists. This test deletes it, so it stops here." >&2; exit 1; }
healthy() { for _ in $(seq 30); do curl -fsS http://127.0.0.1:8030/health >/dev/null 2>&1 && return 0; sleep 1; done; journalctl -u hkmcp-hub --no-pager | tail -30; return 1; }
check() {
  healthy
  test -s /var/lib/hkmcp-hub/setup-token
  test "$(stat -c %U:%a /var/lib/hkmcp-hub)" = hkmcp:700
  test "$(ps -o user= -p "$(systemctl show -p MainPID --value hkmcp-hub)")" = hkmcp
  hkmcp-hub status
  # It comes back after a crash.
  systemctl kill -s KILL hkmcp-hub
  sleep 4
  healthy
  hkmcp-hub stop && ! curl -fsS http://127.0.0.1:8030/health 2>/dev/null
  hkmcp-hub start && healthy
  hkmcp-hub restart && healthy
  # Setup, because a backup without an administrator is refused.
  curl -fsS -H 'content-type: application/json' http://127.0.0.1:8030/api/v1/auth/setup \
    -d "{\"token\":\"$(cat /var/lib/hkmcp-hub/setup-token)\",\"username\":\"tester\",\"password\":\"$(tr -dc a-zA-Z0-9 </dev/urandom | head -c 24)\"}" >/dev/null
  hkmcp-hub backup --output /tmp/hub-test.hkbak
  hkmcp-hub restore /tmp/hub-test.hkbak && healthy
}
echo "== Package"
apt-get install -y "$dist/$name.deb"
check
apt-get install -y --reinstall "$dist/$name.deb" && healthy
apt-get remove -y hkmcp-hub
test -d /var/lib/hkmcp-hub
apt-get purge -y hkmcp-hub
test ! -e /var/lib/hkmcp-hub
echo "== Script"
hash -r # The program is in another folder now.
"$dist/install.sh"
check
"$dist/uninstall.sh" --purge
test ! -e /var/lib/hkmcp-hub && ! systemctl cat hkmcp-hub >/dev/null 2>&1
echo "== All passed"
