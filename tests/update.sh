#!/usr/bin/env bash
# Tests real, signed updates of the hub, from the first check to the way back. Needs minisign, curl and jq.
# It builds three small variations of this source in a temporary folder:
#   0.1.x  the hub as it is    +1  a good update    +2  an update that changes the database and cannot start
# With --service it then installs the .deb in a container with systemd and updates it from a stand-in
# for a private GitHub repository. Needs Docker, and Ubuntu 24.04 here because the programs run in it.
set -euo pipefail
cd "$(dirname "$0")/.."
work="$(mktemp -d)"
hub_pid="" web_pid=""
trap 'kill $hub_pid $web_pid 2>/dev/null || true; docker rm -f "hub-update-$$" >/dev/null 2>&1 || true; rm -rf "$work"' EXIT
export CARGO_TARGET_DIR="$PWD/target/update-test"
now="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)"
good="$(awk -F. '{print $1"."$2"."$3+1}' <<<"$now")" bad="$(awk -F. '{print $1"."$2"."$3+2}' <<<"$now")"
platform="linux-$(uname -m)"

printf 'x\nx\n' | minisign -G -p "$work/pub" -s "$work/key" >/dev/null 2>&1
export HKMCP_UPDATE_PUBKEY="$(tail -1 "$work/pub")"
mkdir "$work/src" "$work/bin" "$work/web" "$work/app" "$work/data"
cp -r Cargo.toml Cargo.lock build.rs rustfmt.toml src migrations packaging tests "$work/src/"
mkdir -p "$work/src/web" && cp -r web/dist "$work/src/web/"
build() { # build <version>
  sed -i "0,/^version = .*/s//version = \"$1\"/" "$work/src/Cargo.toml"
  (cd "$work/src" && cargo build -q --bin hkmcp-hub)
  cp "$CARGO_TARGET_DIR/debug/hkmcp-hub" "$work/bin/$1"
}
build "$now"
build "$good"
sed -i 's|    let hub = Hub::open(data_dir, logs, seed).await?;|    let _ = (seed, logs, stop); db::open(data_dir).await?; bail!("broken on purpose"); #[allow(unreachable_code)] let hub: std::sync::Arc<Hub> = unreachable!();|' "$work/src/src/main.rs"
echo 'CREATE TABLE update_test(x);' >"$work/src/migrations/9999_update_test.sql"
build "$bad"

port=$((20000 + RANDOM % 20000)) files=$((20000 + RANDOM % 20000))
base="http://127.0.0.1:$port"
(cd "$work/web" && exec python3 -m http.server "$files" --bind 127.0.0.1 >/dev/null 2>&1) & web_pid=$!
offer() { # offer <version> <program> <signed comment>
  cp "$2" "$work/web/program"
  echo x | minisign -S -s "$work/key" -m "$work/web/program" -t "$3" >/dev/null 2>&1
  jq -n --arg v "$1" --arg p "$platform" --arg u "http://127.0.0.1:$files/program" --rawfile s "$work/web/program.minisig" \
    '{version: $v, notes: "test", assets: {($p): {url: $u, signature: $s}}}' >"$work/web/latest.json"
}
version() { curl -fsS "$base/health" 2>/dev/null | jq -r .version; }
await() { for _ in $(seq 150); do [ "$(version || true)" = "$1" ] && return 0; sleep 0.2; done; echo "expected version $1, found $(version || true)" >&2; tail -20 "$work/log" >&2; return 1; }
api() { curl -sS -b "$work/cookies" -c "$work/cookies" -H "content-type: application/json" -H "x-csrf-token: ${csrf:-}" "$@"; }

cp "$work/bin/$now" "$work/app/hkmcp-hub"
# The loop stands in for the service manager: it starts the program again after a failure.
(while true; do "$work/app/hkmcp-hub" --data-dir "$work/data" run --bind 127.0.0.1 --port "$port" >>"$work/log" 2>&1 && break; sleep 0.3; done) & hub_pid=$!
await "$now"
csrf="$(api "$base/api/v1/auth/setup" -d "{\"token\":\"$(cat "$work/data/setup-token")\",\"username\":\"admin\",\"password\":\"a long test password\"}" | jq -r .csrf)"
api "$base/api/v1/settings" | jq --arg f "http://127.0.0.1:$files/latest.json" '{settings: (.settings | .updates.feed_url = $f | .marketplace.auto_sync = false)}' >"$work/settings"
api -X PUT "$base/api/v1/settings" -d @"$work/settings" >/dev/null
apply() { api "$base/api/v1/system/update/apply" -d "{\"version\":\"$1\"}"; }
refused() { grep -q "$2" <<<"$1" || { echo "expected a refusal about \"$2\", got: $1" >&2; exit 1; }; [ "$(version)" = "$3" ]; }

echo "1. A file signed for another version is refused"
offer "$good" "$work/bin/$good" "hkmcp-hub 9.9.9 $platform"
refused "$(apply "$good")" "signed for" "$now"
echo "2. A changed file is refused"
offer "$good" "$work/bin/$good" "hkmcp-hub $good $platform"
printf x >>"$work/web/program"
refused "$(apply "$good")" "does not match" "$now"
echo "3. A signed update is found, installed and started, with a backup first"
offer "$good" "$work/bin/$good" "hkmcp-hub $good $platform"
[ "$(api -X POST "$base/api/v1/system/update/check" -d null | jq -r .available)" = true ]
apply "$good" >/dev/null
await "$good"
ls "$work/data/backups" | grep -q .
[ "$(api "$base/api/v1/auth/state" | jq -r .user.username)" = admin ]
for _ in $(seq 50); do [ -e "$work/data/update-pending.json" ] || break; sleep 0.2; done
[ ! -e "$work/data/update-pending.json" ]
echo "4. An older version is refused"
offer "$now" "$work/bin/$now" "hkmcp-hub $now $platform"
refused "$(apply "$now")" "not newer" "$good"
echo "5. An update that does not start is undone by itself"
offer "$bad" "$work/bin/$bad" "hkmcp-hub $bad $platform"
apply "$bad" >/dev/null
sleep 1
await "$good"
grep -q "was restored" "$work/log"
[ "$(api "$base/api/v1/auth/state" | jq -r .user.username)" = admin ]
[ "${1:-}" != --service ] || { kill $hub_pid $web_pid 2>/dev/null || true; tests/support/update-service.sh "$work" "$now" "$good" "$bad" "hub-update-$$"; }
echo "All update tests passed"
