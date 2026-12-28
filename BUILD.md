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

## Tests

```
cargo fmt --check
cargo clippy --all-targets --features test-tools -- -D warnings
cargo test --features test-tools
cd web && npm run lint && npm test
```

The browser tests need Google Chrome and `cargo build --features test-tools --bins`.

| More tests | |
|---|---|
| `cargo test --features test-tools -- --ignored` | Real npm and PyPI packages, and the whole public catalog. Needs internet, Node.js and uv |
| `cargo test --release --features test-tools --test bench -- --ignored --nocapture` | Speed and memory. See [docs/PERFORMANCE.md](docs/PERFORMANCE.md) |
| `tests/update.sh` | Signed updates with a throwaway key. Needs minisign, curl and jq |
| `packaging/test-install.sh dist AMD64` | Installs and removes the package. Only on a throwaway machine |
| `packaging/windows/test-install.ps1` | The same on Windows |

## Sign a release

A hub only updates itself to files signed with your key. Without a key, that feature is off and everything else works.

1. Once: `minisign -G -p hkmcp.pub -s hkmcp.key`. Keep `hkmcp.key` and its password secret, and keep a copy offline.
2. Build with the public key, which is the second line of `hkmcp.pub`: set `HKMCP_UPDATE_PUBKEY=RW...` before every `build.sh`, on Windows too
3. Sign: `scripts/sign-release.sh hkmcp.key https://example.com/hub notes.txt`
4. Upload everything in `dist/` to that address, then set it in the dashboard as the update address, ending in `/latest.json`.

## GitHub Actions

- `ci.yml` runs all checks on Linux, Linux ARM and Windows.
- `release.yml` is started by hand. It builds everything and tests the installers on real Linux and Windows
  machines. With *draft_release* it then makes a **draft** release with the Windows and Ubuntu installers for the version in
  `Cargo.toml`. Publishing the draft on GitHub creates the version tag. The Docker image is only pushed when you choose
  *publish_image*. Set the variable `HKMCP_UPDATE_PUBKEY` and the secrets `MINISIGN_KEY` and `MINISIGN_PASSWORD` to sign.
