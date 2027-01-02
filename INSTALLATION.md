# Installation

You need a 64-bit computer and administrator rights on it. After installing, the hub starts with the machine,
before anyone signs in, and starts again by itself after a failure.

## Files

| File | For |
|---|---|
| `HKMCP-Hub-Linux-AMD64.deb` | Ubuntu 20.04, Debian 11 or newer on Intel and AMD |
| `HKMCP-Hub-Linux-ARM64.deb` | The same on ARM, such as Raspberry Pi OS 64-bit |
| `HKMCP-Hub-Linux-AMD64`, `HKMCP-Hub-Linux-ARM64` | Other Linux systems with systemd and glibc 2.31 or newer |
| `HKMCP-Hub-macOS` | macOS 12 or newer, Apple and Intel chips |
| `HKMCP-Hub-Windows-x64.msi` | Windows 10, 11, Server 2016 or newer |
| `HKMCP-Hub-Windows-x64.exe` | The same program without an installer |
| `HKCUA-Setup-x64.exe`, `HKCUA-Portable-x64.zip`, `HKCUA.exe` | Not the hub: the agent for Windows 10 and 11 computers that AI apps may use. See [docs/COMPUTER-USE.md](docs/COMPUTER-USE.md) |

The [latest release](https://github.com/hazemhak/hkmcp-hub/releases/latest), 0.18.0, is only for Ubuntu, Debian and Raspberry Pi OS.
The files for the other systems, the install scripts and `docker-compose.yml` are in
[0.17.0](https://github.com/hazemhak/hkmcp-hub/releases/tag/v0.17.0). Each release has its own `SHA256SUMS`.

Check a download before you use it: `sha256sum -c SHA256SUMS --ignore-missing`.

## Ubuntu, Debian and Raspberry Pi OS

```
sudo apt install ./HKMCP-Hub-Linux-AMD64.deb
```

The end of the output shows the address for the first setup, for example
`http://192.168.1.21:8030/setup?token=...`. Open it in a browser and create the administrator.

To see the address again:

```
sudo hkmcp-hub open
```

Remove it, keeping your data: `sudo apt remove hkmcp-hub`. Delete the data too: `sudo apt purge hkmcp-hub`.

## Other Linux systems

Download `install.sh` and let it fetch the program, or put both in one folder and leave `--url` out:

```
sudo bash install.sh --url https://github.com/hazemhak/hkmcp-hub/releases/download/v0.17.0
```

Remove it with `sudo ./uninstall.sh`, or `sudo ./uninstall.sh --purge` to delete the data too.

## macOS

The same script, in the Terminal app:

```
curl -fLO https://github.com/hazemhak/hkmcp-hub/releases/download/v0.17.0/install.sh
sudo bash install.sh --url https://github.com/hazemhak/hkmcp-hub/releases/download/v0.17.0
```

The service runs under its own hidden account `_hkmcp`, starts with the Mac, and keeps its data in
`/usr/local/var/hkmcp-hub`. It finds Node.js and uv from Homebrew. It cannot open files in your home folder, so put files
for MCP servers in a folder that everyone may read, such as one in `/Users/Shared`.

- **Stop** with `sudo hkmcp-hub stop`. The hub comes back when the Mac starts, or with `sudo hkmcp-hub start`.
- **Remove** with `sudo hkmcp-hub uninstall`, or `sudo hkmcp-hub uninstall --purge` to delete the data too.
- The program is not signed with an Apple developer certificate. The script removes the mark that macOS gives downloaded
  files, but only from the installed copy.

## Windows

Open the `.msi` file and follow it. Then open **HKMCP Hub** from the Start menu. For the first setup right-click it
and choose **Run as administrator**, because only administrators may read the setup code.

Or, in PowerShell opened with "Run as administrator", in a folder with `install.ps1` and the `.exe`:

```
powershell -ExecutionPolicy Bypass -File .\install.ps1
```

The service runs under its own restricted account (`NT SERVICE\HKMCPHub`) and keeps its data in
`C:\ProgramData\HKMCP-Hub`. Removing the program keeps this folder. `uninstall.ps1 -Purge` deletes it.

To reach the hub from other computers, allow the port once:

```
New-NetFirewallRule -DisplayName "HKMCP Hub" -Direction Inbound -Protocol TCP -LocalPort 8030 -Action Allow -Profile Private,Domain
```

The files are not signed with a commercial certificate, so Windows may show a SmartScreen warning.

## Docker

```
mkdir hkmcp-hub && cd hkmcp-hub
curl -fLO https://github.com/hazemhak/hkmcp-hub/releases/download/v0.17.0/docker-compose.yml
docker compose up -d
docker compose logs hkmcp-hub
```

To build the image from the source instead, clone the repository and run `docker compose up -d --build` in it.

The log shows the setup address. From another computer, replace `localhost` in it with the address of the Docker machine.
Data is in the volume `hkmcp-data`. The image includes Node.js and uv for MCP servers from npm and PyPI.

- **Port.** The dashboard cannot change Docker's port mapping. If you change the port in the dashboard, change
  `ports` in `docker-compose.yml` too. The dashboard reminds you.
- **MCP servers that need Docker** cannot run from inside the container. That would need the Docker socket,
  which gives full control of the machine, so the hub never uses it. Install the hub directly on the machine instead.
- **Servers on your own machine** are at `host.docker.internal` (Docker Desktop) or your machine's network address.

## Without installing

```
./HKMCP-Hub-Linux-AMD64 run
```

Data goes to `~/.local/share/hkmcp-hub`, or the folder you give with `--data-dir`.

## Commands

| Command | |
|---|---|
| `hkmcp-hub status` | Is it running, where, and with which version |
| `hkmcp-hub start`, `stop`, `restart` | Control the service |
| `hkmcp-hub install`, `uninstall` | Add or remove the service |
| `hkmcp-hub open` | Open the dashboard |
| `hkmcp-hub update` | Install a signed update. `--check` only looks |
| `hkmcp-hub backup --output file.hkbak` | Write an encrypted backup |
| `hkmcp-hub restore file.hkbak` | Restore one. `--check` only shows what it holds |
| `hkmcp-hub reset-password <name>` | New password, and two-factor sign-in off |
| `hkmcp-hub reset-network` | Back to port 8030 without HTTPS |

Use `sudo` on Linux and macOS, and an administrator terminal on Windows.

## Update

- **Package**: install the newer `.deb` or `.msi` over the old one. Your data stays. An update from the dashboard replaces only the program,
  so install the `.deb` once when you come from 0.9.0 or older: it brings the service for the Tailscale and Cloudflare Tunnel pages.
- **Script**: run `install.sh` or `install.ps1` again with the newer program.
- **Docker**: `docker compose pull`, then `docker compose up -d`.
- **From the dashboard**: **System Updates**, from the latest GitHub release. See [Signed updates](CONFIGURATION.md#signed-updates).

Before a new version changes the database it saves a copy in the `backups` folder.

## Move to another computer

1. In **Backup and Restore**, create a backup with a passphrase and download it. Linux and Windows backups work on both.
2. Install the hub on the new computer and finish the setup.
3. Upload the backup there, choose **Restore** and enter the passphrase.

The hub first shows what does not fit the new computer, such as Windows paths on Linux or missing programs.
Those servers are turned off until you correct them.
