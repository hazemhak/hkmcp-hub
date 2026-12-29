# Tasks

Only what was really run is listed as tested. Last update: 2026-12-29, version 0.6.0.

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
| 8 | Linux, Windows and macOS services |
| 9 | Builds and installers |
| 10 | Security tests and review |

## Tested

| What | How | Result |
|---|---|---|
| Rust tests | 54 unit tests, 9 gateway, 10 security, 8 operations, 5 marketplace, 8 library. Version 0.1.0 on GitHub also on Windows Server 2022 and ARM64 | Pass |
| Real servers | npm and PyPI packages through the hub; install, upgrade and rollback of an npm package | Pass |
| Official registry | Full download, 108,708 entries in 115 s | Pass |
| Docker catalog | Live download, 313 entries | Pass |
| Dashboard | 21 browser tests in Chrome; pictures in light, dark, English, Arabic and phone size looked at | Pass |
| Services Library | Login, pasted address, renewal and refusals against a mock provider, with and without an own client ID and secret. Several servers behind one login, and changing which. An account that the provider refuses with status 403 and an ordinary answer, as Google does. Real providers up to the login page: Notion and Linear accepted the hub, and the hub built Google's login address for one and for several services with a made-up client. For the 33 services added after 0.2.0, and for those marked "may refuse" before, the provider's own OAuth document offers registration. Of the 136 added in 0.5.0, 129 offer registration in that document, and Mailchimp in its guide (its address was not reached). The other six take the hub's public description instead, which needs a public https address and was not tried | Pass |
| Signed updates | `tests/update.sh`: good update, changed file, wrong version, older version, broken update that changed the database | Pass |
| Updates of the installed package | `tests/update.sh --service`: Ubuntu 24.04 with systemd in a container and a stand-in for a private GitHub repository. Token needed, update from the dashboard, changed file refused by the root side, broken update undone, package removed | Pass |
| Speed and memory | [docs/PERFORMANCE.md](docs/PERFORMANCE.md) | Targets met, except memory with 120 servers (78.6 MB) |
| Linux package and script | Ubuntu 22.04, 24.04 and 24.04 on ARM64: install, crash, backup, restore, remove. Reboot in a container | Pass |
| macOS script | macOS 15 on an Intel Mac and macOS 26 on a Mac with an Apple chip: install, service account and folder rights, crash, backup, restore, install again, remove | Pass |
| Windows package and script | Windows Server 2022: install, service account and folder rights, crash, backup, restore, remove | Pass |
| Docker image | Full build for AMD64 and ARM64 on GitHub. Run with npx and uvx servers in a read-only container | Pass |

## Not tested

- **Windows 10 and 11.** Tested on Windows Server 2022 only
- **The program tests on Macs with an Apple chip.** They run on an Intel Mac. The installer test runs on both
- **macOS before version 15**, and Fedora and other Linux systems that are not Ubuntu
- **A real Raspberry Pi.** Tested on another ARM64 machine
- **Running the ARM64 Docker image.** It was only built
- **Real clients** such as ChatGPT, Claude and Cursor. The tests use the official MCP library, and the client configurations follow each product's documents
- **Registering at the 136 services added in 0.5.0.** Only their public sign-in details were read. Some may still refuse the hub
- **A complete login at a real provider.** The library entries follow the providers' documents. Only the Google entry was used with a real account, by the owner
- **One Google login for several Google services.** Google's documents list the permissions of each service, and the hub asks for all of them at once. Google's login page accepted eight services at once, and its MCP servers then refused seven of them with status 403 until they were turned on in the Google Cloud project. The owner then reported on 2026-12-29 that it works. Which services and tools were tried is not recorded. If not, connect the services one by one
- **An update from a real signed GitHub release.** None exists until there is a signing key
- **`hkmcp-hub update` on Windows** as an installed service

## Open

- [ ] Make a signing key and build with it, so that hubs can update themselves
- [ ] Try the packages on the real server and on your own Windows computer
