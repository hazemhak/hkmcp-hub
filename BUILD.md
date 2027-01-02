# Build

## What you need

- [Rust](https://rustup.rs), current stable
- [Node.js](https://nodejs.org) 22 or newer

```
cd web && npm ci && npm run build && cd ..
cargo run --release -- run --data-dir ./data
```

Build the dashboard first, because the program contains it.

## Release files

On Ubuntu 24.04:

```
sudo apt install wixl msitools python3-pip
pip install --break-system-packages ziglang==0.15.1
cargo install --locked cargo-zigbuild
./build.sh linux
./build.sh arm64
```

The files are in `dist/`, with `SHA256SUMS`. The Linux programs need glibc 2.31 or newer.

The Mac program is built on a Mac with the Xcode command line tools: `./build.sh macos` makes one file for Apple and Intel chips.

The Windows program is built on Windows, because one linked with Ubuntu's MinGW crashes at start. The easy way is the
GitHub workflow below, which builds and tests everything. By hand:

1. On Windows, with Rust, Node.js, Visual Studio Build Tools and Git Bash: `./build.sh windows`. This makes the `.exe`.
2. For the `.msi`, copy the `.exe` to Linux and run `HKMCP_WINDOWS_EXE=<path of the .exe> ./build.sh windows`.
   With `all` instead of `windows` it builds everything.

## Docker image

```
docker compose build
docker buildx build --platform linux/amd64,linux/arm64 -t hkmcp-hub .
```

The second one builds both architectures. Building ARM on Intel needs emulation for the last stage only:
`docker run --privileged --rm tonistiigi/binfmt --install arm64`.

## The computer use agent

The hub contains the files of the agent for Windows, so that computers get the one that fits. Without them everything else works, and the
page *Agent Downloads* points to the releases.

1. On Windows: `RUSTFLAGS="-C target-feature=+crt-static" cargo build --release --locked -p hkcua`. This makes `target/release/HKCUA.exe`.
2. On Ubuntu with `nsis` and `zip`: `packaging/agent.sh HKCUA.exe`. This makes the setup, the portable version and the checksums in `agent-dist/`.
3. Build the hub.

From Linux, `cargo clippy -p hkcua --target x86_64-pc-windows-msvc` checks the code without linking it.

## Tests

```
cargo fmt --all --check
cargo clippy --all-targets --features test-tools -- -D warnings
cargo test --features test-tools
cd web && npm run lint && npm test
```

The tests of Remote Desktop on Linux need `freerdp3-shadow-x11`, `winpr3-utils`, `xvfb`, `xterm` and `x11-xserver-utils`. With Windows itself they run on GitHub (`remote_desktop` in `tests/windows.rs`).

The browser tests need Google Chrome and `cargo build --features test-tools --bins --example mock-nas --example mock-esxi`. Set `HKMCP_TEST_VCSIM` to the path of VMware's `vcsim` (build it in the folder `vcsim` of github.com/vmware/govmomi with `go build`) and the program tests and browser tests also use a simulated ESXi host.

| More tests | |
|---|---|
| `cargo test --features test-tools -- --ignored` | Real npm and PyPI packages, and the whole public catalog. Needs internet, Node.js and uv |
| `tests/installations.sh debian-13 target/debug/examples/installer-media` | Installs a system for real in a virtual machine, the way the hub does it on ESXi. Needs KVM. GitHub runs it for every system when that part changes |
| `cargo test --release --features test-tools --test bench -- --ignored --nocapture` | Speed and memory. See [docs/PERFORMANCE.md](docs/PERFORMANCE.md) |
| `tests/update.sh` | Signed updates with a throwaway key. Needs minisign, curl and jq. With `--service` also as an installed package in a container, which needs Docker |
| `cargo test --features test-tools --test agent -- --ignored --test-threads 1` | The agent on a real Windows desktop, with `HKCUA_EXE` and `HKCUA_LAB` as the top of `tests/agent.rs` says. It moves the mouse, so nobody can use the computer in the meantime |
| `agent/installer/test-install.ps1 agent-dist` | Installs and removes the agent. Only on a throwaway machine |
| `packaging/test-install.sh dist AMD64` | Installs and removes the package. Only on a throwaway machine |
| `packaging/windows/test-install.ps1` | The same on Windows |
| `packaging/test-install-macos.sh dist` | The same on a Mac |

## Sign a release

A hub only updates itself to files signed with your key. Without a key, that feature is off and everything else works.

Once:

1. On your own computer: `minisign -G -p hkmcp.pub -s hkmcp.key`, and choose a password. Keep a copy of `hkmcp.key`
   and the password offline. Without them no installed hub can be updated from the dashboard again.
2. On GitHub, open the repository's **Settings, Secrets and variables, Actions**.
   - Tab **Variables**: `HKMCP_UPDATE_PUBKEY`, the second line of `hkmcp.pub`. It starts with `RW`.
   - Tab **Secrets**: `MINISIGN_KEY`, the text of `hkmcp.key` (its key is one line of 212 characters), and `MINISIGN_PASSWORD`.
3. Make a release with the workflow below and install that one by hand. Hubs from then on update from the dashboard.

By hand, without GitHub: set `HKMCP_UPDATE_PUBKEY=RW...` before every `build.sh`, on Windows too, then run
`scripts/sign-release.sh hkmcp.key https://example.com/hub notes.txt`, upload everything in `dist/` to that address and
enter it in the dashboard as the update address, ending in `/latest.json`.

## GitHub Actions

- `ci.yml` runs all checks on Linux, Linux ARM and Windows. The Mac is left out for now.
- `agent.yml` builds the agent, makes its files, and tests both on Windows Server 2022 and 2025 and on Windows 11 for ARM, where the program runs in emulation. GitHub has no Windows 10, and no Windows 11 for Intel and AMD processors, so `agent/virtual/run.sh` installs Microsoft's evaluations of both in virtual machines and runs the same tests there. Releases do not wait for those two. `release.yml` starts it first.
- `release.yml` with *systems* set to `ubuntu` builds, tests and releases only the two `.deb` packages. The links for other systems in README.md
  and INSTALLATION.md must then name the last release that has their files, because `releases/latest` no longer does. The next release for
  every system needs them back at `releases/latest`.
- `release.yml` without *tests* and with *systems* set to `ubuntu` is the fast way: nothing is tested, and the agent is taken from the last release when it did not change. The Mac files are only tested with *test_mac*.
- `release.yml` is started by hand. It builds everything and tests the installers on real Linux, Windows
  and macOS machines. With *draft_release* it then makes a **draft** release with the files for every system, for the version in
  `Cargo.toml`. Publishing the draft on GitHub creates the version tag. The Docker image is only pushed when you choose
  *publish_image*. With a signing key the release also
  holds `latest.json` and the programs that hubs download to update themselves.
