# Changes

## 0.18.0

For Ubuntu, Debian and Raspberry Pi OS only. The files for Windows, macOS, other Linux systems and Docker are in [0.17.0](https://github.com/hazemhak/hkmcp-hub/releases/tag/v0.17.0).

- **Full control for a Windows computer.** A new choice under *Permissions for AI apps*: apps do everything on that computer without asking you, such as any PowerShell command, every file, programs, updates and restarts. Off for every computer until an administrator reads a warning and confirms it. See [docs/MANAGERS.md](docs/MANAGERS.md#full-control-of-one-machine)
- **Lists as cards.** The computers of the Windows Manager, the SSH servers and the computers of the Computer Use Manager can be shown as a list or as cards. ESXi hosts and NAS devices too. The browser remembers your choice for each
- **One press to get there.** Each list and card has buttons for the terminal of a server, for PowerShell and Remote Desktop of a Windows computer, and for the live view of a computer with the agent
- **Hide the top bar in full screen**, in Remote Desktop and on the screens of virtual machines. A small handle at the top edge brings it back
- Only the hub changed. The agent on your computers stays at 0.16.0
- **These changes were built but not tested**, as [TASKS.md](TASKS.md) says

## 0.17.0

- **Remote Desktop in the Windows Manager.** See the whole Windows desktop of a computer in the dashboard and use it with mouse, keyboard, touch, clipboard and sound, on a computer or a phone. It runs inside the SSH connection, so the port of Remote Desktop can stay closed in the firewall. Off for each computer until an administrator turns it on, only for administrators, and not for AI apps. Windows Home cannot be reached this way. See [docs/WINDOWS-MANAGER.md](docs/WINDOWS-MANAGER.md#remote-desktop)
- **Screens of virtual machines.** See and control the screen of a machine on an ESXi host in the dashboard, with mouse, touch and keyboard, on a computer or a phone. It is VMware's own console, so it also works during an installation or without a network. Off for each host until an administrator allows it, only for administrators, and not for AI apps. See [docs/ESXI.md](docs/ESXI.md#the-screen-of-a-machine). **Only tried with a stand-in for the host, not with a real one**
- Only the hub changed. The agent on your computers stays at 0.16.0
- What was tested, and what was not, is in [TASKS.md](TASKS.md). Remote Desktop was tried with Windows Server 2022, not with Windows 10 or 11, Microsoft accounts or a real phone

## 0.16.0

- **Sign-in from the hub.** The hub can sign an account in on a Windows computer while nobody is signed in, also after a restart, and with any account of the computer that you add. The computer then shows **Nobody is signed in** with a button, and AI apps use `computer_control` with the action `sign_in`. The passwords are entered once at the computer and stay there, encrypted. Off until you turn it on in the hub and at the computer; apps ask you each time, and the computer locks again after the work. How to set it up: [docs/COMPUTER-USE.md](docs/COMPUTER-USE.md#sign-in-from-the-hub). What it means: [SECURITY.md](SECURITY.md#sign-in-from-the-hub)
- **Zoom in the live view of a computer**, up to 8 times: two fingers on a phone, Ctrl and the mouse wheel, or the buttons, also in full screen. It works while you watch and while you control
- **Downloads from the file pages are now done by the browser itself**, as from any other site, because files could arrive empty. When a file cannot be read, the page says why. A link to a file on Windows gives the whole file instead of 0 bytes
- **Synology Photos is gone** from the pages and from the tools for AI apps. Your photos on the NAS are not touched
- Update the hub first, then the agent on each computer. Then press **Accounts…** in the window of the agent. Where remote unlock is on, the window asks you to turn it on once more, because its part in the sign-in screen changed
- What was tested, and what was not, is in [TASKS.md](TASKS.md). Microsoft accounts, work accounts and ordinary computers at home were not

## 0.15.0

- **Allow MCP Access, for every device.** You decide for each server, computer, host and NAS whether AI apps may see and use it. The new page **Device Access** shows them all, with search and changes for many at once. New devices start closed. Devices that apps could use before the update stay open; the others are closed, and a notice shows how many. See [docs/MANAGERS.md](docs/MANAGERS.md#which-devices-ai-apps-may-use)
- **VMware ESXi.** Virtual machines, storage, networks, snapshots and logs of standalone hosts, without vCenter and without SSH. Made for ESXi 6.7. See [docs/ESXI.md](docs/ESXI.md)
- **New machines that install themselves.** Ubuntu, Debian, Rocky Linux, AlmaLinux and, with your own image, Windows Server and Windows 10. The hub downloads and checks the image, answers the installer, tests the result and writes a report
- **Synology NAS.** Storage and health, files, containers and Compose projects, backups, users, network, cameras, Drive, Photos and Download Station. See [docs/SYNOLOGY.md](docs/SYNOLOGY.md)
- **Work over several devices.** An overview and a check of all devices, files from any device to any other, copies of servers and whole virtual machines on a NAS
- **Compact, Full and Custom Mode** for all services at once or each on its own. Connected apps are told about a change. The switch *Advanced Mode* of the Computer Use Manager became Full Mode; your settings are taken over
- Computer use agent: a checkbox on a page that has only just appeared is pressed again when the page lost the first click, and the browser it opens keeps answering while another window covers it
- What was tested, and what was not, is in [TASKS.md](TASKS.md). **ESXi and Synology were only tried with a simulator and a stand-in, not with real devices.** Start with the Monitoring permissions

## 0.14.1

- **Remote unlock for computers that you use over Remote Desktop.** When you closed Remote Desktop, unlocking ended with "The sign-in screen of the computer does not answer". Now the hub signs you in on the computer's own screen, and your open programs appear there until it locks again. Only the agent on the computer needs this version
- After this update, turn remote unlock on again at each computer, in the window of the agent, because only an administrator can replace its part in the sign-in screen. The window says so when it is needed
- Turning remote unlock off and on again no longer uses a file that Windows deletes at its next start

## 0.14.0

- **Chat and talk with the agent at the computer.** HK Computer Use Agent now also works on its own, without a hub or beside one. Choose the AI under **AI models…**: ChatGPT with your subscription or an API key, Google Gemini with an API key, or your own OpenAI-compatible provider. How it works and what it may do: [docs/COMPUTER-USE.md](docs/COMPUTER-USE.md#chat-and-talk-without-a-hub). What was tested, and what was not, is in [TASKS.md](TASKS.md)
- **Remote unlock.** A locked Windows computer can be unlocked from the dashboard, and by AI apps with `computer_control` when you allow it. The Windows password is entered once at the computer and stays there, encrypted. Off until you turn it on in the hub and at the computer. Apps ask you each time, and the computer locks again after the work. How to set it up and what it means: [docs/COMPUTER-USE.md](docs/COMPUTER-USE.md#remote-unlock). What was tested, and what was not, is in [TASKS.md](TASKS.md)
- **Lock** in the menu of a computer, and as an action for apps
- Remote unlock needs this version in the hub and on the computer. For the chat, the agent on the computer is enough
- The agent waits for checkboxes that change a moment later, instead of saying that they did not change

## 0.12.0

- **HK Computer Use Agent for Windows 10.** The same setup now works on 64-bit Windows 10 from version 2004 (build 19041) on, and on Windows 11. Older ones are refused, because they cannot leave the agent's frame out of pictures of the screen. What was tested, and what was not, is in [TASKS.md](TASKS.md)
- Removing the agent tries again when another program holds its shortcut for a moment

## 0.11.2

- **Updates from the dashboard.** This is the first release that is signed, so hubs from this version on can install new versions with **Update now**. Install this one by hand once
- The setup of HK Computer Use Agent waits until the old program has ended, so updating or removing it cannot leave it behind. Programs that open slowly get 30 seconds instead of 15

It also has everything from 0.11.1, which was only a test version:

- **Windows Manager and antivirus programs.** The hub's PowerShell script is now a readable file on the computer, instead of encoded text that runs from memory, which antivirus programs often stop. When one blocks it, the hub says so. See [The hub's script and your antivirus](docs/WINDOWS-MANAGER.md#the-hubs-script-and-your-antivirus)
- The Windows Manager now needs SFTP on the computer, which is on by default in Windows' SSH server, and respects a policy that forbids PowerShell scripts

## 0.11.0

- **Computer Use Manager.** AI apps see and use your Windows 11 computers through the hub: programs, windows, mouse, keyboard, text in any language, Chrome and Edge. A small program, HK Computer Use Agent, runs on each computer and connects to the hub by itself, so no port has to be opened. See [docs/COMPUTER-USE.md](docs/COMPUTER-USE.md)
- **Many steps in one call.** Lists of actions with conditions, repeats and waiting run on the computer, without asking the AI after each step. They can be saved as workflows
- **Live view** of the screen in the browser, with control by hand, pause and emergency stop. **Ctrl+Alt+F12** on the computer stops everything
- **You decide** for each computer what apps may do, with which programs, and what needs your approval. Command windows are off by default
- Setup, portable version and checksums are in the new section of the dashboard and on the release page
- The agent is for 64-bit Windows 11 only. What was tested, and what was not, is in [TASKS.md](TASKS.md)

## 0.10.1

For every system: Windows, macOS, Ubuntu, Debian, Raspberry Pi OS, other Linux systems and Docker. On Windows, macOS, other Linux and Docker this is the first version after 0.8.0, so there it also brings what is new in [0.9.0](#090) and [0.10.0](#0100):

- **Terminals** on your SSH servers, on every system
- **Tailscale and Cloudflare Tunnel** pages. They install and control the programs on Ubuntu. On other Linux systems they control what you installed yourself. On Windows, macOS and in Docker they only explain the steps, which are also in [docs/SECURE-ACCESS.md](docs/SECURE-ACCESS.md#docker-windows-and-macos)

New since 0.10.0:

- On Windows, macOS and in Docker the two pages say what to do there, instead of saying that the program is not installed
- Fixed: the Updates page of the Windows Manager could fail to open on computers with Windows PowerShell 5.1 and a history of updates
- Fixed: an app that connected at the very moment you turned on SSH Manager or Windows Manager could see no tools

## 0.10.0

For Ubuntu, Debian and Raspberry Pi OS only. The files for Windows, macOS, other Linux systems and Docker are in [0.8.0](https://github.com/hazemhak/hkmcp-hub/releases/tag/v0.8.0).

- **Tailscale page.** Install it from the dashboard, sign in, see all devices of your network, and give the hub a secure `https` address: only for your devices, or for everyone with Tailscale Funnel. No domain and no open port needed. With a key of your account also devices, users, invitation keys, DNS and access rules
- **Cloudflare Tunnel page.** Install it, and let the hub make a tunnel with an address on your own domain. The same tunnel can carry other services at home
- Changes that could cut you off go back by themselves unless you confirm them
- Tested with the real programs on Ubuntu 24.04. Not tested yet: Funnel and `https` with a real Tailscale account, a tunnel that is connected to Cloudflare, and installing on ARM64
- Installing from the dashboard works on Ubuntu. Install this version once from the `.deb` package, because an update from the dashboard does not bring the new system service. See [docs/SECURE-ACCESS.md](docs/SECURE-ACCESS.md)

## 0.9.0

For Ubuntu, Debian and Raspberry Pi OS only. The files for Windows, macOS, other Linux systems and Docker are in [0.8.0](https://github.com/hazemhak/hkmcp-hub/releases/tag/v0.8.0).

- **A full terminal on every SSH server**, in the new *Terminal* tab. Several side by side, for programs such as mc, htop, vim, tmux and Hermes Agent, with colours, function keys and the mouse
- **Keep running in the background**, for each terminal: it goes on when you close the browser, and is there again with its output when you come back
- Font size, ten colour schemes, own colours, font and cursor. Search in the output, full screen, and buttons for the keys that phones do not have
- Only administrators can open a terminal. AI apps cannot. See [docs/SSH-MANAGER.md](docs/SSH-MANAGER.md#terminal)
- Also works behind reverse proxies that do not pass on WebSockets

## 0.8.0

- **Full control for one SSH server.** A new switch on the server's page lets AI apps do everything there without approval, also as root, and restart or turn it off. It is off for every server. Turning it on shows a risk warning that you have to confirm, and turning it off takes one click. See [docs/MANAGERS.md](docs/MANAGERS.md#full-control-of-one-machine)
- A red badge shows which servers have it on, and the history marks what ran without the usual approval
- Limits for single apps and keys, read-only keys and the fingerprint check still count

## 0.7.0

- **SSH Manager.** Linux servers, NAS and Raspberry Pi in the dashboard: status, processes, services, logs, packages, files with an editor, commands and background jobs. 41 operations for AI apps, in 9 tools
- **Windows Manager.** The same for Windows computers, over their own OpenSSH Server or on the computer the hub runs on: also applications, Windows Updates, Event Viewer and scheduled tasks. PowerShell sessions are kept open, so simple requests do not wait for PowerShell to start
- Both are off until you turn them on. Machines start with *look only*, and risky steps wait for approval in the dashboard. See [docs/MANAGERS.md](docs/MANAGERS.md)
- Tested with OpenSSH on Ubuntu and with Windows Server 2022. Windows 10 and 11, Synology and Raspberry Pi are not tested yet
- Updating keeps your settings, servers, keys and tools. The database is copied before it changes
- New dependencies: russh and russh-sftp. No other program is needed on the hub or on the machines

## 0.6.0

- **macOS.** The hub runs as a background service on Macs with Apple and Intel chips, macOS 12 or newer. Tested on both
- Releases now hold files for every system: Ubuntu, Debian and Raspberry Pi packages, plain programs for other Linux systems, macOS, and Windows with and without an installer
- `install.sh` works on macOS too, and can fetch the program from the latest release
- `docker-compose.yml` uses the ready-made image, for Intel, AMD and ARM. `docker compose up -d --build` still builds it from the source
- Fixed: building the Docker image from the source failed since 0.4.0, because two files were missing in it

## 0.5.0

- Services Library: 235 entries. The 136 new ones include Trello, Basecamp, DeepL, IFTTT, SurveyMonkey, Hostinger, DigitalOcean, Mailchimp, Shopify, ElevenLabs, Strava and Sonos
- Two new categories: *Shops and shipping*, and *Sport and travel*
- Six of the new services (ElevenLabs, Xero, Shopify, MongoDB Atlas, PagerDuty and ShipHero) only work when the hub has a public https address. The library says so

## 0.4.0

- **System Updates** takes new versions from the latest GitHub release, also from a private repository with a read-only token
- **Update now** works for the installed Ubuntu package: a separate system service checks the signature again, installs, and goes back if the new version does not start
- Copies without a signing key now tell you about new versions too
- Fixed: after a broken update systemd could refuse to start the restored version
- When Google refuses an account, the hub says so in a short message, with a link that turns on the missing services in your own Google project. Before, it showed Google's whole answer, hundreds of kilobytes long
- Errors that several services of one entry share are shown once
- Fixed: a server that let the hub connect but refused its tool list showed as online, without tools and without a reason

## 0.3.1

- Fixed: services that use your own client ID and secret, such as Google, showed "relative URL without a base" after the sign-in and offered no tools. An existing sign-in works again without a new one

## 0.3.0

- One Google account for Gmail, Calendar, Drive, Docs, Sheets, Slides, Tasks, Contacts and Chat. Set Google up once, tick the services, sign in once. The choice can change later. Google accounts from 0.2.0 keep working
- Services Library: 99 entries, with TickTick, Any.do, Evernote, Fastmail, Cal.com, Tally, Typeform, Readwise, Postman, Datadog and others
- 23 services that might have refused the hub are now known to let it register
- Fixed: an app such as Claude connected but saw no tools. The approval page starts with *Read-only*, which hides every tool that nobody confirmed. The page now shows the real number of tools and does not approve access to none
- **Connections** shows how many tools a connected app sees, and switches it between all tools and read-only without connecting again

## 0.2.0

- Services Library: 65 official MCP servers with a login page, such as Gmail, Notion and GitHub, in 12 categories, with search, filters and several accounts per service
- Guided one-time setup for services that need your own client, such as Google and Slack. All services of one provider share it
- Sign-in from a hub without a domain name: copy the address of the last page and paste it into the hub. Also for servers you already have
- Google sign-ins renew themselves

## 0.1.0

The first version.

- Gateway for local programs, npx, uvx, Docker, Streamable HTTP, HTTP+SSE, REST and OpenAPI, with progress, cancellation, time limits, reconnects and start on demand
- Endpoints with their own tools, users, limits and read-only access
- Marketplace with the official MCP Registry, private registries, GitHub, npm, PyPI and Docker, and approval before anything runs
- Accounts with three roles, two-factor sign-in, API keys and OAuth for clients
- Dashboard in English and Arabic, dark and light
- Encrypted backups, restore on another system, signed updates with an automatic way back
- Linux and Windows services, packages, and a Docker image
