#!/usr/bin/env bash
# The second half of tests/update.sh --service. Updates the installed .deb inside a container.
#   update-service.sh <folder with bin/, key> <version now> <good version> <broken version> <container name>
set -euo pipefail
cd "$(dirname "$0")/../.."
work="$1" now="$2" good="$3" bad="$4" box="$5"
root="$work/deb"
install -Dm755 "$work/bin/$now" "$root/usr/bin/hkmcp-hub"
for f in hkmcp-hub.service hkmcp-hub-update.service hkmcp-hub-update.path hkmcp-hub-access.service hkmcp-hub-access.socket; do install -Dm644 "packaging/$f" "$root/usr/lib/systemd/system/$f"; done
mkdir -p "$root/DEBIAN" "$work/github"
sed -e "s/@VERSION@/$now/" -e "s/@ARCH@/$(dpkg --print-architecture)/" -e "s/@SIZE@/1/" packaging/debian/control >"$root/DEBIAN/control"
install -m755 packaging/debian/{postinst,prerm,postrm} "$root/DEBIAN/"
chmod 755 "$root"
dpkg-deb --root-owner-group -Zgzip --build "$root" "$work/hub.deb" >/dev/null

cat >"$work/github/server.py" <<'PY'
# Answers like GitHub's API does for a private repository.
import http.server, os
class H(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        ok = self.headers.get("authorization") == "Bearer test-token"
        path = "/github" + ("/release.json" if self.path.endswith("/releases/latest") else self.path)
        if self.path.startswith("/asset/") and ok:
            self.send_response(302); self.send_header("location", f"http://localhost:9000/file/{os.path.basename(path)}"); self.end_headers(); return
        if self.path.startswith("/file/"):
            ok, path = not self.headers.get("authorization"), "/github/" + os.path.basename(path)
        if not ok or not os.path.isfile(path):
            self.send_response(404); self.end_headers(); return
        data = open(path, "rb").read()
        self.send_response(200); self.send_header("content-length", str(len(data))); self.end_headers(); self.wfile.write(data)
http.server.ThreadingHTTPServer(("127.0.0.1", 9000), H).serve_forever()
PY

offer() { # offer <version> [bytes added after signing]
  local p="linux-$(uname -m)"
  rm -f "$work/github/program"*
  cp "$work/bin/$1" "$work/github/program"
  echo x | minisign -S -s "$work/key" -m "$work/github/program" -t "hkmcp-hub $1 $p" >/dev/null 2>&1
  jq -n --arg v "$1" --arg p "$p" --rawfile s "$work/github/program.minisig" \
    '{version: $v, assets: {($p): {url: "https://github.com/a/b/releases/download/v\($v)/program", signature: $s}}}' >"$work/github/latest.json"
  jq -n --arg v "$1" '{tag_name: "v\($v)", html_url: "https://github.com/a/b/releases/tag/v\($v)", body: "News", published_at: null,
    assets: [("latest.json", "program") | {name: ., url: "http://127.0.0.1:9000/asset/\(.)"}]}' >"$work/github/release.json"
}
in_box() { docker exec -i "$box" "$@"; }
api() { in_box curl -sS -b /root/c -c /root/c -H "content-type: application/json" -H "x-csrf-token: ${csrf:-}" "$@"; }
hub=http://127.0.0.1:8030/api/v1
version() { in_box curl -fsS http://127.0.0.1:8030/health 2>/dev/null | jq -r .version; }
fail() { echo "FAILED: $*" >&2; in_box journalctl -u hkmcp-hub -u hkmcp-hub-update --no-pager | tail -40 >&2; exit 1; }
await() { for _ in $(seq 60); do [ "$(version || true)" = "$1" ] && return 0; sleep 1; done; fail "expected version $1, found $(version || true)"; }
failure() { api "$hub/system" | jq -r '.update_failure.error // ""'; }
apply() { api "$hub/system/update/apply" -d "{\"version\":\"$1\"}"; }

echo "Service: build the container"
docker build -q -t hkmcp-update-test - >/dev/null <<'D'
FROM ubuntu:24.04
RUN apt-get update -q && DEBIAN_FRONTEND=noninteractive apt-get install -qy --no-install-recommends systemd dbus adduser ca-certificates curl python3 libgcc-s1
CMD ["/lib/systemd/systemd"]
D
docker run -d --privileged --cgroupns=host -v /sys/fs/cgroup:/sys/fs/cgroup:rw --tmpfs /run --tmpfs /tmp -v "$work/github:/github:ro" -v "$work/hub.deb:/hub.deb:ro" --name "$box" hkmcp-update-test >/dev/null
for _ in $(seq 30); do in_box systemctl is-active -q dbus.socket 2>/dev/null && break; sleep 1; done
in_box sh -c 'echo HKMCP_TEST_GITHUB_API=http://127.0.0.1:9000 >/etc/hkmcp-hub.env; systemd-run -q --unit github python3 /github/server.py'
in_box dpkg -i /hub.deb >/dev/null
await "$now"
token="$(in_box cat /var/lib/hkmcp-hub/setup-token)"
csrf="$(api "$hub/auth/setup" -d "{\"token\":\"$token\",\"username\":\"admin\",\"password\":\"a long test password\"}" | jq -r .csrf)"
[ "$(api "$hub/system" | jq -r .update_method)" = service ] || fail "the update service is not ready"

echo "S1. Without a token the private repository is not visible, with one the release is found"
offer "$good"
api "$hub/system/update/check" -d null | jq -e '.error | contains("access token")' >/dev/null || fail "no hint about the token"
api -X PUT "$hub/update-token" -d '{"token":"test-token"}' >/dev/null
api "$hub/system/update/check" -d null | jq -e --arg v "$good" '.available and .latest.version == $v and .latest.notes == "News"' >/dev/null || fail "release not found"
api "$hub/settings" | grep -q test-token && fail "the token is shown"
echo "S2. The root side refuses a changed program, whatever the hub's user asks for"
in_box sh -c "mkdir -p /var/lib/hkmcp-hub/update && cp /github/program /var/lib/hkmcp-hub/update/program && echo x >>/var/lib/hkmcp-hub/update/program && chown -R hkmcp: /var/lib/hkmcp-hub/update"
jq -n --arg v "$good" --rawfile s "$work/github/program.minisig" '{version: $v, signature: $s, url: "http://127.0.0.1:8030"}' |
  in_box setpriv --reuid hkmcp --regid hkmcp --clear-groups sh -c 'cat >/var/lib/hkmcp-hub/x && mv /var/lib/hkmcp-hub/x /var/lib/hkmcp-hub/update-request.json'
for _ in $(seq 20); do [ -z "$(failure)" ] || break; sleep 0.5; done
[[ "$(failure)" == *"does not match"* && "$(version)" = "$now" ]] || fail "not refused: $(failure)"
echo "S3. Update from the dashboard"
apply "$good" | jq -e .ok >/dev/null || fail "the update was not accepted"
await "$good"
for _ in $(seq 20); do in_box systemctl is-active -q hkmcp-hub-update.service || break; sleep 0.5; done
[ -z "$(failure)" ] || fail "$(failure)"
[ "$(in_box stat -c %U:%a /usr/bin/hkmcp-hub)" = root:755 ] || fail "wrong owner of the program"
[ "$(in_box /usr/bin/hkmcp-hub --version)" = "hkmcp-hub $good" ] || fail "the program was not replaced"
echo "S4. An update that changes the database and does not start is undone"
offer "$bad"
apply "$bad" | jq -e .ok >/dev/null || fail "the update was not accepted"
for _ in $(seq 90); do [[ "$(failure 2>/dev/null || true)" == *"is back"* ]] && break; sleep 1; done
[[ "$(failure)" == "version $bad did not start. Version $good is back" && "$(version)" = "$good" ]] || fail "not undone: $(failure)"
[ "$(api "$hub/auth/state" | jq -r .user.username)" = admin ] || fail "the sign-in was lost"
[ -z "$(in_box find /var/lib/hkmcp-hub -user root)" ] || fail "files of root in the data folder"
echo "S5. Removing the package leaves nothing behind"
in_box dpkg --purge hkmcp-hub >/dev/null 2>&1
in_box sh -c '[ ! -e /usr/bin/hkmcp-hub ] && [ ! -e /usr/bin/hkmcp-hub.old ] && [ ! -e /var/lib/hkmcp-hub ] && ! systemctl is-active -q hkmcp-hub-update.path && ! systemctl is-active -q hkmcp-hub-access.socket' || fail "something is left"
