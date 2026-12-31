#!/usr/bin/env bash
# Installs Windows 10 in a throwaway virtual machine and tests the agent there. For a Linux machine with KVM.
#   agent/windows10/run.sh <folder with agent-dist and tests-out>
# Uses Microsoft's 90-day evaluation of Windows 10 Enterprise 22H2, which is made for tests, and keeps nothing of it.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
files="$(cd "$1" && pwd)"
work="$(mktemp -d)"
mkdir "$work/web" "$work/cd"
cd "$work"
curl -fsSL --retry 3 -o windows.iso 'https://go.microsoft.com/fwlink/p/?LinkID=2208844&clcid=0x409&culture=en-us&country=US' &
iso=$!
curl -fsSL --retry 3 -o web/chrome.msi https://dl.google.com/dl/chrome/install/googlechromestandaloneenterprise64.msi
cp "$here/autounattend.xml" cd/
genisoimage -quiet -J -r -o answers.iso cd
cp "$here/guest.ps1" web/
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
  -nic user,model=e1000e -vga std -device qemu-xhci -device usb-tablet -rtc base=localtime \
  -display none -monitor unix:monitor,server,nowait &
vm=$!
trap 'kill $vm $server 2>/dev/null || true; rm -rf "$work"' EXIT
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
while [ ! -e web/done.txt ] && kill -0 $vm 2>/dev/null && [ $((SECONDS - start)) -lt "${LIMIT:-3000}" ]; do
  sleep 10
  now="$(grep -oE '"(GET|PUT) [^ ]*' server.log | tr -d '"' | tail -1 || true)"
  if [ "$now" != "$said" ]; then said="$now"; echo "$((SECONDS - start)) s: $now"; fi
  if [ $((SECONDS - start - shown)) -ge 240 ]; then shown=$((SECONDS - start)); screen 320x; fi
done
if [ ! -e web/done.txt ]; then
  echo "No result."
  screen 640x
fi
cat web/setup.txt web/tests.txt 2>/dev/null || true
echo "Setup and tests ended with: $(cat web/done.txt 2>/dev/null || echo nothing)"
[ "$(tr -d '\r\n' <web/done.txt 2>/dev/null)" = "0 0" ]
