#!/usr/bin/env bash
# Builds the release files into dist/. See BUILD.md.
#   ./build.sh linux     program and .deb for 64-bit Intel and AMD
#   ./build.sh arm64     program and .deb for 64-bit ARM, such as a Raspberry Pi
#   ./build.sh windows   program and .msi for 64-bit Windows
#   ./build.sh macos     program for Macs with Apple and Intel chips. Only on a Mac
#   ./build.sh all       everything. HKMCP_MACOS_PROGRAM adds the Mac program
# The hub contains the computer use agent when agent-dist/ holds its files: packaging/agent.sh makes them.
set -euo pipefail
cd "$(dirname "$0")"
target="${1:-linux}"
version="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)"
# Programs run on every system with at least this C library: Debian 11, Ubuntu 20.04 or newer.
glibc=2.31
mkdir -p dist

say() { printf '\n== %s\n' "$*"; }
need() { command -v "$1" >/dev/null || { echo "$1 is missing. $2" >&2; exit 1; }; }

web() {
  say "Dashboard"
  need npm "Install Node.js 22 or newer."
  (cd web && npm ci --no-audit --no-fund && npm run build)
}
zig() {
  need cargo-zigbuild "Run: cargo install --locked cargo-zigbuild"
  if ! command -v zig >/dev/null && ! python3 -c 'import ziglang' 2>/dev/null; then
    echo "zig is missing. Run: pip install ziglang" >&2
    exit 1
  fi
}
deb() { # deb <architecture> <program>
  local root
  root="$(mktemp -d)"
  install -Dm755 "$2" "$root/usr/bin/hkmcp-hub"
  for f in hkmcp-hub.service hkmcp-hub-update.service hkmcp-hub-update.path hkmcp-hub-access.service hkmcp-hub-access.socket; do
    install -Dm644 "packaging/$f" "$root/usr/lib/systemd/system/$f"
  done
  install -Dm644 LICENSE "$root/usr/share/doc/hkmcp-hub/copyright"
  for f in README INSTALLATION CONFIGURATION SECURITY TROUBLESHOOTING; do
    install -Dm644 "$f.md" "$root/usr/share/doc/hkmcp-hub/$f.md"
  done
  mkdir -p "$root/DEBIAN"
  sed -e "s/@VERSION@/$version/" -e "s/@ARCH@/$1/" -e "s/@SIZE@/$(du -sk "$root" | cut -f1)/" packaging/debian/control >"$root/DEBIAN/control"
  install -m755 packaging/debian/postinst packaging/debian/prerm packaging/debian/postrm "$root/DEBIAN/"
  chmod 755 "$root"
  dpkg-deb --root-owner-group -Zxz --build "$root" "dist/HKMCP-Hub-Linux-${1^^}.deb"
  rm -rf "$root"
}
linux() { # linux <rust architecture> <debian architecture>
  say "Linux $2"
  zig
  rustup target add "$1-unknown-linux-gnu" >/dev/null
  cargo zigbuild --release --locked --target "$1-unknown-linux-gnu.$glibc" --bin hkmcp-hub
  cp "target/$1-unknown-linux-gnu/release/hkmcp-hub" "dist/HKMCP-Hub-Linux-${2^^}"
  need dpkg-deb "Install dpkg."
  deb "$2" "dist/HKMCP-Hub-Linux-${2^^}"
}
windows() {
  say "Windows x64"
  if [ -n "${HKMCP_WINDOWS_EXE:-}" ]; then
    cp "$HKMCP_WINDOWS_EXE" dist/HKMCP-Hub-Windows-x64.exe
  else
    # Works without Visual C++ files on the computer.
    RUSTFLAGS="-C target-feature=+crt-static" cargo build --release --locked --bin hkmcp-hub
    cp target/release/hkmcp-hub.exe dist/HKMCP-Hub-Windows-x64.exe
    say "The .exe is ready. The .msi is made on Linux: HKMCP_WINDOWS_EXE=<this file> ./build.sh windows"
    return
  fi
  need wixl "Run: sudo apt install wixl"
  wixl --arch x64 -D "Version=$version" -D "Program=dist/HKMCP-Hub-Windows-x64.exe" -o dist/HKMCP-Hub-Windows-x64.msi packaging/windows/hkmcp-hub.wxs
  # wixl cannot add a folder to PATH, so this adds what Windows Installer needs for it.
  need msibuild "Run: sudo apt install msitools"
  # An upgrade removes the old version first, before anything is changed.
  msibuild dist/HKMCP-Hub-Windows-x64.msi \
    -q "UPDATE \`InstallExecuteSequence\` SET \`Sequence\` = 1450 WHERE \`Action\` = 'RemoveExistingProducts'" \
    -q "CREATE TABLE \`Environment\` (\`Environment\` CHAR(72) NOT NULL, \`Name\` CHAR(255) NOT NULL LOCALIZABLE, \`Value\` CHAR(255) LOCALIZABLE, \`Component_\` CHAR(72) NOT NULL PRIMARY KEY \`Environment\`)" \
    -q "INSERT INTO \`Environment\` (\`Environment\`, \`Name\`, \`Value\`, \`Component_\`) VALUES ('HubPath', '=-*PATH', '[~];[INSTALLDIR]', 'Program')" \
    -q "INSERT INTO \`InstallExecuteSequence\` (\`Action\`, \`Sequence\`) VALUES ('RemoveEnvironmentStrings', 3300)" \
    -q "INSERT INTO \`InstallExecuteSequence\` (\`Action\`, \`Sequence\`) VALUES ('WriteEnvironmentStrings', 5200)"
}

macos() {
  say "macOS"
  if [ -n "${HKMCP_MACOS_PROGRAM:-}" ]; then
    cp "$HKMCP_MACOS_PROGRAM" dist/HKMCP-Hub-macOS
    chmod 755 dist/HKMCP-Hub-macOS
    return
  fi
  need lipo "Build this on a Mac with the Xcode command line tools."
  rustup target add aarch64-apple-darwin x86_64-apple-darwin >/dev/null
  export MACOSX_DEPLOYMENT_TARGET=12.0
  cargo build --release --locked --bin hkmcp-hub --target aarch64-apple-darwin --target x86_64-apple-darwin
  lipo -create -output dist/HKMCP-Hub-macOS target/{aarch64,x86_64}-apple-darwin/release/hkmcp-hub
  # Macs with Apple chips only start signed programs. This signature names no publisher.
  codesign --force --sign - dist/HKMCP-Hub-macOS
}

case "$target" in linux | arm64 | windows | macos | all) ;; *) sed -n '2,9p' "$0" >&2; exit 2 ;; esac
# Programs for Windows that Ubuntu's MinGW links crash at start, so the program itself is built on Windows.
if [[ "$target" =~ ^(windows|all)$ && -z "${HKMCP_WINDOWS_EXE:-}" && "$(uname -s)" = Linux ]]; then
  echo "Build the Windows program on Windows first, then set HKMCP_WINDOWS_EXE to its path. See BUILD.md." >&2
  exit 1
fi
web
case "$target" in
  linux) linux x86_64 amd64 ;;
  arm64) linux aarch64 arm64 ;;
  windows) windows ;;
  macos) macos ;;
  all)
    linux x86_64 amd64
    linux aarch64 arm64
    windows
    if [ -n "${HKMCP_MACOS_PROGRAM:-}" ]; then macos; fi
    ;;
esac
cp packaging/install.sh packaging/uninstall.sh packaging/install.ps1 packaging/uninstall.ps1 docker-compose.yml dist/
# The agent for Windows computers is also there on its own.
if [ -f agent-dist/version.txt ]; then
  cp agent-dist/HKCUA.exe agent-dist/HKCUA-Setup-x64.exe agent-dist/HKCUA-Portable-x64.zip agent-dist/SHA256SUMS.txt dist/
else
  echo "Note: agent-dist/ is empty, so this hub cannot offer the computer use agent. See BUILD.md."
fi
say "Checksums"
if ! command -v sha256sum >/dev/null; then sha256sum() { shasum -a 256 "$@"; }; fi
(cd dist && sha256sum HKMCP-Hub-* install.* uninstall.* | tee SHA256SUMS)
