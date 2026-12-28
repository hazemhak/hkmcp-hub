# Tasks

Only what was really run is listed as tested. Last update: 2026-12-28, version 0.1.0.

## Done

| Phase | |
|---|---|
| 1 | Backend, database, sign-in |
| 2 | MCP gateway |
| 3 | Dashboard, English and Arabic |
| 4 | Marketplace |
| 5 | Endpoints, keys, permissions |
| 6 | Monitoring, logs, performance |
| 7 | Backup, restore, updates |
| 8 | Linux and Windows services |
| 9 | Builds and installers |
| 10 | Security tests and review |

## Tested

| What | How | Result |
|---|---|---|
| Rust tests | 47 unit tests, 9 gateway, 10 security, 8 operations, 5 marketplace | Pass |
| Real servers | npm and PyPI packages through the hub; install, upgrade and rollback of an npm package | Pass |
| Official registry | Full download, 108,708 entries in 115 s | Pass |
| Docker catalog | Live download, 313 entries | Pass |
| Dashboard | 14 browser tests in Chrome; pictures in light, dark, English, Arabic and phone size looked at | Pass |
| Signed updates | `tests/update.sh`: good update, changed file, wrong version, older version, broken update | Pass |
| Speed and memory | [docs/PERFORMANCE.md](docs/PERFORMANCE.md) | Targets met, except memory with 120 servers (78.6 MB) |
| Linux package and script | Ubuntu 24.04 with systemd in a container: install, crash, reboot, backup, restore, remove | Pass |
| Linux ARM64 program | Under emulation (qemu), with one MCP server | Works |
| Windows program | Under Wine 9: hub, one MCP server, service start, stop, status and removal | Works |
| Docker image | Last stage only, on an Ubuntu base because Debian's servers were not reachable: read-only container with npx and uvx servers | Works |

## Not tested

- **A real Windows computer.** Wine cannot run the whole `.msi` or `hkmcp-hub install`. `release.yml` does this on a Windows machine
- **A real Raspberry Pi**, and the ARM `.deb`
- **The complete Docker build** and the ARM image
- **The GitHub workflows.** They need a repository
- **Real clients** such as ChatGPT, Claude and Cursor. The tests use the official MCP library, and the client configurations follow each product's documents
- **Servers that ask for OAuth**, against a real provider

## Open

- [ ] Choose the GitHub repository and run the workflows
- [ ] Make a signing key and build with it, so that hubs can update themselves
- [ ] Try the packages on the real server and on a real Windows computer
