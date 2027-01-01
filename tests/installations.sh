#!/usr/bin/env bash
# Installs a system for real, in a throwaway virtual machine, with the same discs that the hub gives to a new machine on ESXi.
# The machine has the controllers and network cards of VMware, as QEMU copies them. Needs Linux with KVM.
#   tests/installations.sh <system, such as debian-13> <path of the example installer-media>
set -euo pipefail
system="$1"
media="$(realpath "$2")"
work="$(mktemp -d)"
cd "$work"
ssh-keygen -q -t ed25519 -N '' -f key
export SSH_KEY="$(cat key.pub)" TEST_PASSWORD='not-A-secret+7'
case "$system" in
  # Microsoft's evaluations, which are made for tests. Nothing of them is kept.
  windows-10) url='https://go.microsoft.com/fwlink/p/?LinkID=2208844&clcid=0x409&culture=en-us&country=US' sum= ;;
  windows-server-2022) url='https://go.microsoft.com/fwlink/p/?LinkID=2195280&clcid=0x409&culture=en-us&country=US' sum= ;;
  *) read -r url sum <<<"$("$media" "$system")" ;;
esac
echo "Image: ${url##*/}"
for _ in 1 2 3 4 5; do curl -fsSL --retry 3 -C - -o image.iso "$url" && break; sleep 5; done
if [ -n "$sum" ]; then echo "$sum  image.iso" | sha256sum -c -; fi
"$media" "$system" image.iso .

disk=pvscsi net=vmxnet3 limit=1800 cpu=host firmware=()
case "$system" in
  windows*) disk=mptsas1068 net=e1000e limit=3600
    cpu=host,hv_relaxed,hv_vapic,hv_spinlocks=0x1fff,hv_time,hv_vpindex,hv_runtime,hv_synic,hv_stimer,hv_reset,hv_frequencies,hv_tlbflush,hv_ipi ;;
  # The hub starts Debian with EFI.
  debian*) cp /usr/share/OVMF/OVMF_VARS_4M.fd vars.fd
    firmware=(-drive if=pflash,format=raw,readonly=on,file=/usr/share/OVMF/OVMF_CODE_4M.fd -drive if=pflash,format=raw,file=vars.fd) ;;
esac
qemu-img create -q -f qcow2 disk.qcow2 60G
drive=(-device "$disk,id=scsi" -device scsi-hd,drive=disk,bus=scsi.0,bootindex=1)
machine() {
  qemu-system-x86_64 -machine q35,accel=kvm -cpu "$cpu" -smp 4,sockets=1,cores=4 -m 6G "${firmware[@]}" \
    -drive if=none,id=disk,file=disk.qcow2,cache=unsafe "${drive[@]}" \
    -nic "user,model=$net,hostfwd=tcp:127.0.0.1:2222-10.0.2.50:22" -vga std -display none -monitor unix:monitor,server,nowait "$@" &
  vm=$!
}
trap 'kill $vm 2>/dev/null || true; rm -rf "$work"' EXIT
start=$SECONDS
# The log is all that can be looked at afterwards, so pictures of the screen go there.
screen() {
  printf 'screendump %s/screen.ppm\n' "$work" | socat - unix:monitor >/dev/null || true
  sleep 2
  echo "$((SECONDS - start)) s: the screen, as a JPEG in base64:"
  convert screen.ppm -resize 640x -quality 35 jpg:- | base64 -w 0 || true
  echo
}
# The installer of Rocky and AlmaLinux keeps its logs on other pages of the same screen. They say why one takes so long.
logs() {
  case "$system" in rocky*|alma*) ;; *) return 0 ;; esac
  if [ $((SECONDS - start)) -lt 480 ]; then return 0; fi
  for page in 3 6 1; do
    printf 'sendkey ctrl-b\nsendkey %s\n' $page | socat - unix:monitor >/dev/null || true
    sleep 1
    if [ $page != 1 ]; then screen; fi
  done
}
discs=(-drive if=none,id=dvd,file=image.iso,media=cdrom,readonly=on -device ide-cd,drive=dvd,bus=ide.1,bootindex=2)
if [ -e answers.iso ]; then discs+=(-drive if=none,id=answers,file=answers.iso,media=cdrom,readonly=on -device ide-cd,drive=answers,bus=ide.2); fi
machine "${discs[@]}"
if [[ "$system" == windows* ]]; then
  # Shows if Windows gets along with this copy of the controller. If not, the rest is tried with a plain SATA disk.
  sleep 180
  screen
  if [ "$(convert screen.ppm -format '%[fx:maxima>0.05]' info:)" = 0 ]; then
    echo "NOTE: Windows does not start with QEMU's $disk. Trying a SATA disk."
    kill $vm; wait $vm 2>/dev/null || true
    drive=(-device ide-hd,drive=disk,bus=ide.0,bootindex=1)
    machine "${discs[@]}"
  fi
fi
shown=0
while kill -0 $vm 2>/dev/null; do
  sleep 5
  if [ $((SECONDS - start)) -gt "$limit" ]; then screen; echo "The installation did not end."; exit 1; fi
  if [ $((SECONDS - start - shown)) -ge 240 ]; then shown=$((SECONDS - start)); screen; logs; fi
done
echo "Installed and turned off after $((SECONDS - start)) s."

# Like the hub: without the discs, and the first start decides.
# The EFI of Ubuntu's QEMU package cannot read from a PVSCSI disk, unlike that of VMware. The installer could, so only this start uses SATA.
case "$system" in debian*) drive=(-device ide-hd,drive=disk,bus=ide.0,bootindex=1) ;; esac
machine
inside() { ssh -i key -p 2222 -o BatchMode=yes -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null -o LogLevel=ERROR -o ConnectTimeout=20 anna@127.0.0.1 "$@"; }
start=$SECONDS
until inside hostname >/dev/null 2>&1; do
  sleep 5
  if [ $((SECONDS - start)) -gt 600 ]; then screen; echo "The new system does not answer."; exit 1; fi
done
echo "Answers after $((SECONDS - start)) s."
# It answers before everything is up.
if [[ "$system" != windows* ]]; then
  echo "State of the system: $(timeout 300 ssh -i key -p 2222 -o BatchMode=yes -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null -o LogLevel=ERROR -o ConnectTimeout=60 anna@127.0.0.1 'systemctl is-system-running --wait; systemctl --failed --no-legend --plain' 2>&1 || true)"
fi
bad=0
check() { # what, expected, answer
  if [[ "$3" == *"$2"* ]]; then echo "ok: $1"; else echo "WRONG: $1: $3"; bad=1; fi
}
inside_as_root() { inside "echo '$TEST_PASSWORD' | sudo -S -p '' $1" 2>&1; }
check "host name" hub-test-1 "$(inside hostname)"
if [[ "$system" == windows* ]]; then
  check "time zone" "Egypt Standard Time" "$(inside 'tzutil /g')"
  check "the script of the profile" ran "$(inside 'type C:\profile-script.txt')"
  check "no answers left behind" gone "$(inside 'if exist C:\Windows\Panther\unattend.xml (echo there) else (echo gone)')"
  check "administrator" anna "$(inside 'net localgroup Administrators')"
  check "signing in by itself is over" ok "$(inside 'reg query "HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Winlogon" /v DefaultPassword >nul 2>&1 && echo password left || echo ok')"
else
  for _ in $(seq 36); do [[ "$(inside id -nG)" == *docker* ]] && break; sleep 5; done
  check "Docker without sudo" docker "$(inside id -nG)"
  check "Docker runs" Server "$(inside docker version 2>&1)"
  if [ $bad = 1 ]; then inside_as_root 'journalctl -b -u docker --no-pager -n 30' | tail -30; fi
  check "Docker Compose" ompose "$(inside 'docker compose version || docker-compose --version' 2>&1)"
  check "password and sudo" "uid=0" "$(inside_as_root id)"
  check "time zone" Africa/Cairo "$(inside 'readlink -f /etc/localtime; cat /etc/timezone 2>/dev/null' || true)"
  check "a package" tree "$(inside 'command -v tree' 2>&1)"
  check "VMware Tools are there" vmtoolsd "$(inside 'command -v vmtoolsd' 2>&1)"
  check "the script of the profile" ran "$(inside_as_root 'cat /root/profile-script.txt')"
  check "the last step is gone" "No such file" "$(inside_as_root 'ls /root/hkmcp-last.sh')"
  check "the address" 10.0.2.50 "$(inside ip -4 addr)"
  check "the whole disk" ok "$(inside 'df --output=size -BG / | tail -1 | tr -dc 0-9' | awk '{print ($1 > 40) ? "ok" : "only " $1 " GB"}')"
fi
exit $bad
