# Tasks

Only what was really run is listed as tested. Last update: 2027-01-02, version 0.18.0.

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
| 11 | SSH Manager and Windows Manager |
| 12 | Tailscale and Cloudflare Tunnel |
| 13 | Computer Use Manager and the agent for Windows 10 and 11 |
| 14 | Access of AI apps to each device, tool modes, VMware ESXi, Synology NAS, work over several devices |

## Tested

| What | How | Result |
|---|---|---|
| Rust tests | 146 unit tests, 5 for the agent's protocol, 5 for Tailscale and Cloudflare Tunnel, 8 for device access and Synology, 4 for ESXi, 8 gateway, 10 security, 1 for Remote Desktop, 8 operations, 6 marketplace, 3 library. Version 0.1.0 on GitHub also on Windows Server 2022 and ARM64 | Pass |
| Real servers | npm and PyPI packages through the hub; install, upgrade and rollback of an npm package | Pass |
| Official registry | Full download, 108,708 entries in 115 s | Pass |
| Docker catalog | Live download, 313 entries | Pass |
| Dashboard | 42 browser tests in Chrome; pictures in light, dark, English, Arabic and phone size looked at | Pass |
| Services Library | Login, pasted address, renewal and refusals against a mock provider, with and without an own client ID and secret. Several servers behind one login, and changing which. An account that the provider refuses with status 403 and an ordinary answer, as Google does. Real providers up to the login page: Notion and Linear accepted the hub, and the hub built Google's login address for one and for several services with a made-up client. For the 33 services added after 0.2.0, and for those marked "may refuse" before, the provider's own OAuth document offers registration. Of the 136 added in 0.5.0, 129 offer registration in that document, and Mailchimp in its guide (its address was not reached). The other six take the hub's public description instead, which needs a public https address and was not tried | Pass |
| Signed updates | `tests/update.sh`: good update, changed file, wrong version, older version, broken update that changed the database | Pass |
| Updates of the installed package | `tests/update.sh --service`: Ubuntu 24.04 with systemd in a container and a stand-in for a private GitHub repository. Token needed, update from the dashboard, changed file refused by the root side, broken update undone, package removed | Pass |
| Speed and memory | [docs/PERFORMANCE.md](docs/PERFORMANCE.md) | Targets met, except memory with 120 servers (78.6 MB) |
| Linux package and script | Ubuntu 22.04, 24.04 and 24.04 on ARM64: install, crash, backup, restore, remove. Reboot in a container | Pass |
| macOS script | macOS 15 on an Intel Mac and macOS 26 on a Mac with an Apple chip: install, service account and folder rights, crash, backup, restore, install again, remove | Pass |
| Windows package and script | Windows Server 2022: install, service account and folder rights, crash, backup, restore, remove | Pass |
| Docker image | Full build for AMD64 and ARM64 on GitHub. Run with npx and uvx servers in a read-only container | Pass |

**SSH Manager and Windows Manager**

| What | How | Result |
|---|---|---|
| Linux servers | 8 tests against real OpenSSH servers in throwaway folders: two servers at once, own ports, RSA and Ed25519 keys with and without passphrase, wrong credentials, unknown and changed fingerprints, shared connections, a server that goes away and comes back, limits, time limits, cancelled commands and jobs, files with links that lead outside, odd names and Unicode, a small Ubuntu package installed and removed, profiles, approvals and their reuse, Compact and Full Mode, backup moved to another hub. On x64 and ARM64 | Pass |
| Full control | Off by default. Refused without the confirmed warning, for an operator and for an API key, and not turned on by adding, editing or copying a server. When on: a command as root (stand-in for `sudo`) and a prepared command that needs approval ran without one. The server beside it still asked, and limits of an app and read-only keys still held. Off again: the old rules at once. Also in a real browser with an app's command. Restart and shutdown only as far as the decision that no approval is needed | Pass |
| Terminals | Against real OpenSSH servers, in the program tests and in Chrome: several at once, window size, one that went on without a browser and one that ended, output while nobody looked, more output than is kept, a second window, `exit`, a server turned off, an administrator who lost the role, refused for operators and other people, a socket without the page's token. mc with function keys and mouse, htop, vim, tmux and Hermes Agent 0.19 (start screen, menu and `/help`, no AI model behind it), colours and size after a reload. Behind nginx without WebSockets | Pass |
| Passwords and sudo | A test SSH server that asks for a password, and a stand-in for `sudo` | Pass |
| Windows | Windows Server 2022, as the hub's own computer and over its OpenSSH Server with a key, with PowerShell 5.1 and 7: status, processes, services, applications, event logs, scheduled tasks, files with Unicode names, a 5 MB file both ways, time limits, a small program and a task made and removed, a service stopped and set, protected processes refused. Also the pages in a real browser | Pass |
| Dashboard | Real browser: a server added with its fingerprint check, files made, edited, sent, fetched, renamed and deleted, a command, and an app's command that ran only after approval. Every page in light, dark, English, Arabic and phone size | Pass |
| Update of an existing hub | A hub made with the released 0.6.0 program, then started with this version: settings, servers, tools, endpoints and keys the same, database copied first | Pass |
| Speed | [docs/PERFORMANCE.md](docs/PERFORMANCE.md#ssh-manager-and-windows-manager) | Targets met on test machines, except the combined Windows status over SSH (315 ms, target 300) |

**The Windows Manager's script and antivirus programs**

| What | How | Result |
|---|---|---|
| Microsoft Defender turned on, Windows Server 2022 and 2025 | The way before (encoded, from memory) and the new file, with PowerShell 5.1 and 7, local, over SSH, and with PowerShell as login shell. Microsoft's harmless test text was blocked in both ways, so the protection was working | Defender blocks neither way |
| Avast | Reported by the owner on 2026-12-31, not run by the tests: Avast blocked the way before in 0.11.0 (IDP.HELU.CMD.Generic24, a command line detection), and *Test and detect system* works with 0.11.1 and Avast on | Works |
| A blocked file, and a policy against scripts | Defender with a file it blocks, and the policy, on the same computers: what PowerShell and SFTP say. The hub's messages for it with a stand-in | Pass |
| The task that installs updates | The real task as SYSTEM, with a stand-in for the installation. Task and file are gone afterwards | Pass |

**Tailscale and Cloudflare Tunnel**

| What | How | Result |
|---|---|---|
| Real programs | Ubuntu 24.04 with systemd in a container, controlled through the hub: Tailscale 1.106.6 and cloudflared 2026.12.2 installed from their own sources, cloudflared uninstalled. A real Tailscale sign-in link. Then a network of two devices with headscale in place of Tailscale's servers: list, ping, settings, exit node, undo by hand and after 60 seconds, disconnect and connect, sign out | Pass |
| Real visitor address | A request through the real `tailscale serve`, over plain http, with an invented `X-Forwarded-For`: the audit log had the device's address | Pass |
| Tunnel service | The real cloudflared started under its service with a token from the stand-in and accepted it. Cloudflare's network was not reachable | Pass |
| Both pages and all actions | 5 program tests and 4 in Chrome, with stand-ins for both programs and both providers: from nothing to a public address, account key, devices, users, keys, DNS, access rules, tunnel, addresses, new secret, removal, refusal for others than administrators | Pass |
| The root service | Refuses requests without the key, unknown actions and values that are not valid. An MCP server cannot read the key | Pass |
| Package | Update from the released 0.9.0 package starts the new service. Purge leaves nothing | Pass |

**Computer use agent**

| What | How | Result |
|---|---|---|
| Agent on real desktops | 8 tests with a real MCP client, hub and agent on Windows 11 (an ARM64 machine that runs the x64 program), Windows Server 2022 and 2025, and Windows 10 Enterprise 22H2 (Microsoft's evaluation, in a virtual machine), one screen of 1024×768: a test program with every kind of control, Notepad, dialogs, clipboard, English, Arabic and emoji, dragging, wheel, pictures, conditions, repeats, blocked programs and shortcuts, passwords not read | Pass |
| Chrome and Edge | A form in both, through the browser's own protocol and through Windows and the mouse; tabs, back, scripts | Pass |
| Keeping control | Ctrl+Alt+F12 while typing, pause and resume, waiting while a person moves the mouse, time limits, an app that ends its own work, live view, mouse and keyboard by hand from the dashboard | Pass |
| Connection | The hub ended in the middle of a request: the work stopped, was not repeated, and the agent came back. Two agents at once. A hub with its own certificate, with the right and a wrong fingerprint | Pass |
| Setup | Install, start menu, start with Windows, upgrade over a running agent, settings kept, portable version, removal, on the same four systems | Pass |
| Hub | 7 tests with a stand-in for the agent: pairing codes that work once, revoked and wrong tokens, permissions, approvals, workflows, live view, history without typed text | Pass |
| Dashboard | 2 tests in Chrome with the same stand-in, and every page looked at in light, dark, English, Arabic and phone size | Pass |
| Remote unlock | A locked desktop with a real agent and hub, on Windows Server 2022 and 2025: unlock, lock again after the time, after an emergency stop, a changed Windows password (one try, then deleted), the new password, turned off without anything left, no password in the history. Unlocking took 100 to 210 ms. The same steps on Windows 10 22H2 and Windows 11 (x64) in virtual machines, also signing in by hand at the keyboard: 220 to 300 ms | Pass |
| Sign-in from the hub | On Windows 10 22H2 and Windows 11 (x64) in virtual machines, after a real restart and with nobody signed in: two accounts set up, a wrong password refused, the first signed in and a program used, the second refused while the desktop is open and signed in behind the lock, the first again with its program still running, locked again after the time, turned off without anything left, no password in the history. Also while Windows replaces its sign-in screen: the hub asks again by itself. Signing in took 5 to 7 s, 15 to 17 s when the first request was lost, and 1 to 3 s for an account that was still signed in. 4 of 4 runs with the final version; before the correction 2 of 7 lost a request | Pass |
| Remote unlock after Remote Desktop | On Windows 10 22H2 and Windows 11 (x64) in virtual machines, with FreeRDP as the visitor: connect, close, unlock from the hub, work in a program, lock again, unlock again. Three times in a row, also with the add-on set up while the sign-in screen was already open. Unlocking took 430 to 620 ms | Pass |
| Speed | [docs/PERFORMANCE.md](docs/PERFORMANCE.md#computer-use-agent) | Targets met on the test machines, except by the slowest pictures on two of them |

**Device access, ESXi and Synology**

No real ESXi host and no real NAS was used. ESXi was tried against `vcsim`, the simulator of VMware's govmomi project. The stand-in for the NAS was
written for these tests. It offers the functions that a real NAS with DSM 7.2 listed (`tests/fixtures/synology-apis.json`), but its answers follow guides and guesses. Passing here does not prove that a real device answers the same.

| What | How | Result |
|---|---|---|
| The switch for AI apps | With the official MCP library: a closed device is in no list and refused by id, name and address, in grouped and single tools and in work over two devices, and nothing reaches it. Closing ends a request that runs and makes approvals void. Operators and keys cannot open one | Pass |
| Modes | Compact, Full and Custom for all and for one service, changed while an app was connected, which was told | Pass |
| Update of a hub with 0.14.0 | Data made with the released program: groups, prepared commands, credentials, full control, modes and a paired computer the same, usable devices still open, others closed, and the same 58 tools for the app | Pass |
| ESXi | Simulator: certificate shown, trusted and changed, lists and details, machines made, changed, copied, started, stopped and deleted, disks, network cards, port groups, snapshots, files, a whole backup to the stand-in NAS and its restore | Pass |
| Screens of machines | A stand-in for the host that gives out the ticket: off at first, only administrators, other people's sessions and pages refused, one use, closed when turned off or not fetched, recorded without the ticket. In Chrome: picture, mouse, keys, the phone's keyboard, only watching, real size, a phone with touch. The picture also from QEMU's own VNC server | Pass |
| Machines that install themselves | All steps against the simulator with the real Ubuntu Server 24.04 image. The simulator runs no systems | Pass |
| Systems that install themselves | `tests/installations.sh` on GitHub: the real installers in virtual machines with the discs that the hub makes. Checked afterwards over SSH: name, address, account, time zone, packages, Docker, whole disk, own script, and that no answers stay behind. 14 systems: Ubuntu Server 22.04, 24.04 and 26.04, Ubuntu Desktop 24.04, Debian 12 and 13, Rocky Linux and AlmaLinux 8, 9 and 10, Windows 10, Windows Server 2022. Linux with copies of VMware's PVSCSI disk controller and VMXNET3 network card. Windows with a SATA disk, because it does not start reliably with QEMU's copy of the LSI Logic SAS controller | Pass |
| Synology | Stand-in: sign-in with password and with a code, a session that ends, changed certificate, files inside and outside the allowed folders, links that lead out, storage, containers, Compose files that ask for too much, projects changed from outside, reverse proxy, cameras, Drive, Photos, downloads | Pass |
| Work over several devices | Overview, check, copying files between an SSH server, the stand-in NAS and the simulator with a comparison afterwards, packing a server's folders | Pass |
| Dashboard | 3 tests in Chrome, and every page and dialog looked at in English, Arabic, light, dark and phone size | Pass |
| Speed | [docs/PERFORMANCE.md](docs/PERFORMANCE.md#devices-esxi-and-synology) | Measured |

**Remote Desktop in the Windows Manager**

| What | How | Result |
|---|---|---|
| Windows itself | Windows Server 2022 on GitHub, with an account made for the test, through the computer's own SSH server: Remote Desktop turned on by the hub, a wrong password refused, first sign-in, a text of 400 letters in German and Arabic with an emoji typed into Notepad, the clipboard both ways, the menu of the right mouse button, a new size without a new sign-in, sound, a second window that takes over and finds Notepad as it was, signing out. Pictures of it looked at | Pass |
| The hub's side | FreeRDP's server on Linux, AMD64 and ARM64: off at first, only administrators, other pages refused, no password, wrong password, nothing listening, picture, mouse, keys, turned off while open, no password in the log | Pass |
| Dashboard | In Chrome with FreeRDP's server: setting up, asking for the password, mouse, keys, keys that stay pressed are let go, Ctrl+V sends the text first. On a phone, in Arabic and dark: two fingers zoom, one moves, a tap clicks, the phone's keyboard types | Pass |

**Chat and voice of the agent, without a hub**

| What | How | Result |
|---|---|---|
| Chat on real desktops | Windows 11 (the ARM64 machine), Windows Server 2022 and 2025, and Windows 10 Enterprise 22H2 and Windows 11 (x64) in virtual machines, with a stand-in for the AI provider: an own provider set up in the window, a task that opens a program, types and saves, a picture sent to the model, the question before reading the clipboard answered with no, Stop while the question is open, a blocked command window, Ctrl+Alt+F12 in the middle of the work, a new chat, closing and opening again. An agent of the hub worked on the same desktop | Pass |
| The windows | Pictures of the chat, the settings and the question looked at in English, on Windows Server 2025 | Fine |
| Providers | OpenAI's and the OpenAI-compatible way of answering, in pieces, with tools, errors and stopping; the sign-in with ChatGPT, its renewal and refusals; speech to text and back. All against stand-ins that follow the providers' documents | Pass |
| Voice | Windows' own voice said "Open the calculator, please" into a file, and Windows' own recognition understood it. Finding where speech starts and ends, with made-up sound | Pass |

## Not tested

- **Everything new in 0.18.0**: full control of a Windows computer, lists as cards, the buttons for terminal, PowerShell, Remote Desktop and live view, and the hidden top bar in full screen. It was only built: the code compiles and the dashboard passes its type check. The tests for full control of a Windows computer were run after the release was built: who may do what, and the switch. No real Windows computer was involved. The owner tries this version on their own computers. The installers of 0.18.0 were not tried either
- **The Mac**, from 0.18.0 on. Its tests are left out for now

- **A real ESXi host**, of any version. Logs, start with the host, and taking disks out through VMware's export are not in the simulator at all. They follow VMware's documents
- **A real Synology NAS.** Synology has no public guide for most functions besides files, downloads and cameras. Most likely to need a fix: reverse proxy, system logs, Drive search, details of backups, and building Compose projects
- **Any installation on a real ESXi host.** Windows with the LSI Logic SAS controller that it gets there is the least certain part. Windows Server 2016, 2019 and 2025 were not installed anywhere
- **Signatures (GPG) of installation images.** The hub only compares the SHA-256 from the maker's site
- **Windows 11 as a virtual machine.** Not offered, because a standalone host has no virtual TPM
- **ChatGPT, Claude and Hermes with the new tools.** The tests use the official MCP library

- **Remote Desktop to Windows 10 and 11**, to computers at home, and with Microsoft, work or domain accounts. Only a local account on Windows Server 2022 was used
- **Remote Desktop on a real phone**, in Firefox and Safari, the touchpad mode and its dragging, and how sound and films feel over a slow connection. Sound arrived from Windows, but nobody listened to it in a browser

- **The chat with real accounts**: OpenAI, a ChatGPT subscription, Gemini, Ollama and LM Studio. Only stand-ins were used
- **Talking with a real microphone and loudspeaker**, and Arabic speech
- **The Arabic look of the chat windows** on a real Arabic Windows

- **Antivirus programs other than Microsoft Defender and Avast** with the Windows Manager's script

- **The computer use agent on an ordinary Windows 11 computer at home** with an Intel or AMD processor and a graphics card. The Windows 11 test machine has an ARM processor and no graphics card
- **The agent on an ordinary Windows 10 computer, and on Windows 10 before 22H2**, such as version 2004 and LTSC 2021. The setup accepts them, because Microsoft's documentation says that everything the agent uses is there from version 2004 on
- **Several screens, and screens with scaling** such as 150 %. The test machines have one screen without scaling
- **ChatGPT and Hermes with the computer use agent.** The tests use the official MCP library
- **A signed update of the agent from the dashboard.** The checks of version and signature have tests, the exchange of the program has not
- **The agent at administrator prompts and over Remote Desktop.** It refuses these by design, and that was not tried on a real desktop
- **Remote unlock after a restart of Windows**, when it was turned off and on again before. Every setup now has a file of its own, because Windows deletes the old one at its next start; the tests do not restart the computer
- **Sign-in from the hub on an ordinary computer at home**: with a Microsoft account, a work account, Wi-Fi that connects only after signing in, a BitLocker PIN, an antivirus program such as Avast, or a hub with a certificate of its own authority. Also an update of the service from the dashboard
- **Remote unlock on an ordinary computer at home**, also after Microsoft's own Remote Desktop program, with a Microsoft account, a work account, an account that signs in with a PIN or a face, a screen that Windows turned off, or an antivirus program such as Avast. The tests use local accounts with a password. Computers with an ARM processor cannot use it

- **Tailscale Funnel and Serve over https with a real Tailscale account**, and the certificate. Headscale does not have them. The commands follow Tailscale's program, and a stand-in was used
- **The real APIs of Tailscale and Cloudflare**, and a tunnel that is connected to Cloudflare. They follow the providers' official libraries, and stand-ins were used. How the tunnel reports Cloudflare's locations is not confirmed
- **Installing Tailscale or cloudflared on Ubuntu other than 24.04**, and on ARM64

- **Antigravity in a terminal**, and terminals from a real phone, Firefox, Safari or a real Synology proxy. The phone size was only looked at in Chrome
- **Windows 10 and 11.** Tested on Windows Server 2022 only
- **The managers with real machines at home.** No Synology, Raspberry Pi, Windows 10, 11 or Server 2019 and 2025 computer was tried. Lists of packages and services on Synology, Alpine, Fedora and Arch follow their documents
- **Passwords of real accounts, domain accounts and a real `sudo`.** Stand-ins were used, because the tests may not create accounts
- **Restart, shutdown, and installing Windows updates or applications.** Their checks, refusals and approvals are tested, the last step is not
- **ChatGPT and Hermes with the managers.** The tests use the official MCP library
- **The program tests on Macs with an Apple chip.** They run on an Intel Mac. The installer test runs on both
- **macOS before version 15**, and Fedora and other Linux systems that are not Ubuntu
- **A real Raspberry Pi.** Tested on another ARM64 machine
- **Running the ARM64 Docker image.** It was only built
- **Real clients** such as ChatGPT, Claude and Cursor. The tests use the official MCP library, and the client configurations follow each product's documents
- **Registering at the 136 services added in 0.5.0.** Only their public sign-in details were read. Some may still refuse the hub
- **A complete login at a real provider.** The library entries follow the providers' documents. Only the Google entry was used with a real account, by the owner
- **One Google login for several Google services.** Google's documents list the permissions of each service, and the hub asks for all of them at once. Google's login page accepted eight services at once, and its MCP servers then refused seven of them with status 403 until they were turned on in the Google Cloud project. The owner then reported on 2026-12-29 that it works. Which services and tools were tried is not recorded. If not, connect the services one by one
- **An update from a real signed GitHub release.** 0.11.2 is the first one, so the next release can show it
- **`hkmcp-hub update` on Windows** as an installed service

## Open

- [ ] Use Remote Desktop with your own Windows 10 and 11 computers, and from your phone
- [ ] Open the screen of a machine on a real ESXi host. So far only a stand-in gave out the ticket, with its own small VNC server and with the one of QEMU
- [ ] Try the ESXi and Synology services on real devices, first with *Monitoring*
- [ ] Try an update from one signed release to the next
- [ ] Try the packages on the real server and on your own Windows computer
