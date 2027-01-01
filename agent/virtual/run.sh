#!/usr/bin/env bash
# Installs Windows 10 or 11 in a throwaway virtual machine and tests the agent there. For a Linux machine with KVM.
#   agent/virtual/run.sh <10 or 11> <folder with agent-dist and tests-out>
# Uses Microsoft's 90-day evaluation of Windows Enterprise, which is made for tests, and keeps nothing of it.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
case "$1" in
  10) link='https://go.microsoft.com/fwlink/p/?LinkID=2208844&clcid=0x409&culture=en-us&country=US' ;;
  11) link='https://go.microsoft.com/fwlink/?LinkId=2382600&clcid=0x409&culture=en-us&country=us' ;;
  *) echo "Windows 10 or 11?" >&2; exit 1 ;;
esac
files="$(cd "$2" && pwd)"
work="$(mktemp -d)"
mkdir "$work/web" "$work/cd"
cd "$work"
# Goes on where a broken download ended.
(for _ in 1 2 3 4 5; do curl -fsSL --retry 3 -C - -o windows.iso "$link" && exit 0; sleep 5; done; exit 1) &
iso=$!
curl -fsSL --retry 3 -o web/chrome.msi https://dl.google.com/dl/chrome/install/googlechromestandaloneenterprise64.msi
cp "$here/autounattend.xml" cd/
# Without a security chip Windows 11 refuses. The setup of Windows 10 hung in the one run that had these lines.
if [ "$1" = 10 ]; then sed -i '/<!-- This machine has no/,/<\/RunSynchronous>/d' cd/autounattend.xml; fi
genisoimage -quiet -J -r -o answers.iso cd
cp "$here/guest.ps1" web/
# Only the test after the restart, while somebody works on that.
[ -z "${QUICK:-}" ] || echo yes >web/quick.txt
cp "$here/../installer/test-install.ps1" "$files/"
(cd "$files" && zip -qr "$work/web/files.zip" agent-dist tests-out test-install.ps1)
wait $iso
cat >server.py <<'PY'
import http.server, os, shutil
class H(http.server.SimpleHTTPRequestHandler):
    def do_PUT(self):
        with open(os.path.basename(self.path) + ".part", "wb") as f:
            left = int(self.headers["Content-Length"])
            while left > 0:
                b = self.rfile.read(min(left, 65536))
                f.write(b)
                left -= len(b)
        os.rename(os.path.basename(self.path) + ".part", os.path.basename(self.path))
        self.send_response(201)
        self.end_headers()
http.server.ThreadingHTTPServer(("127.0.0.1", 8000), H).serve_forever()
PY
(cd web && exec python3 ../server.py) >server.log 2>&1 &
server=$!
qemu-img create -q -f qcow2 disk.qcow2 60G
qemu-system-x86_64 -machine q35,accel=kvm -cpu host,hv_relaxed,hv_vapic,hv_spinlocks=0x1fff,hv_time,hv_vpindex,hv_runtime,hv_synic,hv_stimer,hv_reset,hv_frequencies,hv_tlbflush,hv_ipi -smp 4,sockets=1,cores=4 -m 8G \
  -drive if=none,id=disk,file=disk.qcow2,cache=unsafe -device ide-hd,drive=disk,bus=ide.0,bootindex=1 \
  -drive if=none,id=dvd,file=windows.iso,media=cdrom,readonly=on -device ide-cd,drive=dvd,bus=ide.1,bootindex=2 \
  -drive if=none,id=answers,file=answers.iso,media=cdrom,readonly=on -device ide-cd,drive=answers,bus=ide.2 \
  -nic user,model=e1000e,hostfwd=tcp:127.0.0.1:3390-:3389 -vga std -device qemu-xhci -device usb-tablet -rtc base=localtime \
  -serial file:serial.txt -display none -monitor unix:monitor,server,nowait &
vm=$!
trap 'kill $vm $server ${hands:-} 2>/dev/null || true; rm -rf "$work"' EXIT
start=$SECONDS
said=
# The log is all that can be looked at afterwards, so pictures of the screen go there.
screen() {
  printf 'screendump %s/screen.ppm\n' "$work" | socat - unix:monitor >/dev/null || true
  sleep 2
  echo "$((SECONDS - start)) s: the screen, as a JPEG in base64:"
  convert screen.ppm -resize "$1" -quality 40 jpg:- | base64 -w 0 || true
  echo
}
shown=0
# The person at the keyboard: signs in with the password when a test asks for it.
hands() {
  while :; do
    if [ -e web/type-password.txt ]; then
      rm web/type-password.txt
      screen 480x
      for k in esc '' v i r t u a l 1 '' ret; do
        if [ -n "$k" ]; then echo "sendkey $k" | socat - unix:monitor >/dev/null || true; sleep 0.3; else sleep 3; fi
      done
    fi
    # Somebody who uses the computer over Remote Desktop for a moment.
    if [ -e web/visit.txt ]; then
      rm web/visit.txt
      timeout 15 xvfb-run -a xfreerdp /v:127.0.0.1:3390 /u:tester /p:virtual1 /cert:ignore /size:1024x768 >>visits.txt 2>&1 || true
      echo "The visitor left." >>visits.txt
      screen 480x
    fi
    sleep 1
  done
}
hands &
hands=$!
while [ ! -e web/done.txt ] && kill -0 $vm 2>/dev/null && [ $((SECONDS - start)) -lt "${LIMIT:-3600}" ]; do
  sleep 10
  now="$(grep -oE '"(GET|PUT) [^ ]*' server.log | tr -d '"' | tail -1 || true)"
  if [ "$now" != "$said" ]; then said="$now"; echo "$((SECONDS - start)) s: $now"; fi
  # It says something every 20 seconds while it tests.
  lines="$(wc -l <server.log)"
  if [ "$lines" != "${before:-}" ]; then before="$lines"; heard=$SECONDS; fi
  if [ -e web/setup.txt ] && [ $((SECONDS - heard)) -gt 300 ]; then echo "Nothing heard for 5 minutes."; break; fi
  # The setup of Windows hangs now and then, always in the same place and before anything of ours is there.
  if [ -z "$said" ] && [ $((SECONDS - start)) -gt 1000 ] && [ -z "${AGAIN:-}" ]; then
    screen 480x
    echo "The setup of Windows hangs. Once more."
    kill $vm $server $hands
    trap - EXIT
    rm -rf "$work"
    cd /
    AGAIN=1 exec "$here/run.sh" "$1" "$files"
  fi
  if [ $((SECONDS - start - shown)) -ge 240 ]; then shown=$((SECONDS - start)); screen 320x; fi
done
if [ ! -e web/done.txt ]; then
  echo "No result."
  screen 640x
  echo "What the machine said over its serial port:"
  tr -d '\r' <serial.txt | tail -c 6000 || true
fi
for f in setup tests unlock signin; do
  if [ -e web/$f.txt ]; then cat web/$f.txt; elif [ -e web/so-far-$f.txt ]; then echo "$f, so far:"; cat web/so-far-$f.txt; fi
done
cat web/running.txt 2>/dev/null || true
[ ! -e visits.txt ] || tail -n 40 visits.txt
echo "Setup, tests, remote unlock and signing in after a restart ended with: $(cat web/done.txt 2>/dev/null || echo nothing)"
[ "$(tr -d '\r\n' <web/done.txt 2>/dev/null)" = "$([ -z "${QUICK:-}" ] && echo "0 0 0 0" || echo "0 skipped skipped 0")" ]
