# HKMCP Hub

**One address for all your MCP servers.**

HKMCP Hub is a program you run on your own computer or server. It connects to many MCP servers and online services,
and offers their tools to assistants such as Claude, ChatGPT, Cursor, VS Code and Hermes Agent through a single address.
You manage it in a web dashboard, in English or Arabic.

[**Download the latest release**](https://github.com/hazemhak/hkmcp-hub/releases/latest) ·
[Install](#install) · [First steps](#first-steps) · [Update](#update) · [Help](#help) · [What changed](CHANGELOG.md)

![The Overview page: six servers online, 41 tools, and charts of requests and response times](docs/images/overview.webp)

## What it does

- **Services Library.** 235 online services in 14 categories, such as Gmail, Notion, GitHub, TickTick, Trello and Shopify. You sign in on the service's own login page. One Google sign-in covers all the Google services you tick.
- **Marketplace.** The official MCP Registry, kept up to date and searchable without internet. Optional npm, GitHub, Docker and private registries. Nothing runs before an administrator approves the exact command.
- **Gateway.** Local programs, npx, uvx, Docker, remote servers (Streamable HTTP and the older HTTP+SSE), REST APIs and OpenAPI documents. Requests go straight to the right server. No AI model sits in between.
- **SSH Manager and Windows Manager.** Look after Linux servers, NAS, Raspberry Pi and Windows computers from the dashboard, and let AI apps help within limits you set. Every machine starts with *look, not touch*, and risky steps wait for your approval. For a Linux server you trust to an app completely, one switch gives it [full control](docs/MANAGERS.md#full-control-of-one-ssh-server). Nothing is installed on the other machines. [How to start](docs/MANAGERS.md)
- **Computer Use Manager.** AI apps see and use your Windows 10 and 11 computers: programs, mouse, keyboard, Chrome and Edge, a whole task in one call. You set the limits, watch live, take over, and stop everything with Ctrl+Alt+F12. A small program on the computer does the work. [How to start](docs/COMPUTER-USE.md)
- **Terminals.** Full terminals on your Linux servers, in the browser and as many as you like, for programs such as mc, htop, vim and tmux. Each can keep running when you close the browser. [More](docs/SSH-MANAGER.md#terminal)
- **Tailscale and Cloudflare Tunnel.** Give the hub a secure `https` address without opening a port. With Tailscale Funnel you need no domain. On Ubuntu the dashboard installs and manages both, and shows all your Tailscale devices. On other systems it explains the steps. [How to start](docs/SECURE-ACCESS.md)
- **Endpoints.** As many addresses as you like, such as `/mcp/home` or `/mcp/research`, each with its own tools, users and limits.
- **Security.** Accounts and roles, two-factor sign-in, API keys, OAuth, encrypted credentials, an audit log, and read-only access that only includes tools an administrator confirmed.
- **Operation.** Runs as a service on Linux, Windows and macOS, or in Docker. Encrypted backups, usage charts, live logs, and network changes that undo themselves if you cannot reach the new address.

## Screenshots

| Services Library | Marketplace |
|---|---|
| ![Services in categories, each with a Connect button](docs/images/library.webp) | ![The server catalog with categories and filters](docs/images/marketplace.webp) |
| **SSH Manager** | **Terminal** |
| ![One Linux server with its connection, processor, memory and system](docs/images/ssh.webp) | ![The file manager mc in a terminal in the browser](docs/images/terminal.webp) |
| **Tailscale**, with example devices | **Playground** |
| ![A list of four devices with address, system and state](docs/images/tailscale.webp) | ![A tool that was run, with its result](docs/images/playground.webp) |
| **Connect a client** | **Arabic and dark** |
| ![Ready-made configuration for Claude Code](docs/images/connect.webp) | ![The Services Library in Arabic with the dark theme](docs/images/arabic.webp) |

<details>
<summary>On a phone</summary>

<img src="docs/images/phone.webp" alt="The Overview page on a phone" width="300">

</details>

## Install

| Your system | How |
|---|---|
| Ubuntu 20.04, Debian 11, Raspberry Pi OS 64-bit or newer | [`.deb` package](#ubuntu-debian-and-raspberry-pi) |
| Windows 10, 11, Server 2016 or newer | [`.msi` installer](#windows) |
| macOS 12 or newer, Apple and Intel chips | [Install script](#macos) |
| Fedora and other Linux with systemd and glibc 2.31 or newer | [Install script](#other-linux-systems) |
| NAS and any other computer with Docker | [Docker](#docker) |

The hub itself needs nothing else. Some MCP servers do: those started with `npx` need [Node.js](https://nodejs.org),
those with `uvx` need [uv](https://docs.astral.sh/uv/), and those with `docker` need Docker. The hub tells you what is
missing before it installs one. Services from the Services Library need none of these.

### Ubuntu, Debian and Raspberry Pi

On Intel and AMD:

```
wget https://github.com/hazemhak/hkmcp-hub/releases/latest/download/HKMCP-Hub-Linux-AMD64.deb
sudo apt install ./HKMCP-Hub-Linux-AMD64.deb
```

On a Raspberry Pi and other 64-bit ARM computers:

```
wget https://github.com/hazemhak/hkmcp-hub/releases/latest/download/HKMCP-Hub-Linux-ARM64.deb
sudo apt install ./HKMCP-Hub-Linux-ARM64.deb
```

The end of the output shows the address for the first setup, with a setup code in it. To see it again: `sudo hkmcp-hub open`.

If you use the Ubuntu firewall, allow the port for your network: `sudo ufw allow 8030/tcp`.

### Windows

1. Download [HKMCP-Hub-Windows-x64.msi](https://github.com/hazemhak/hkmcp-hub/releases/latest/download/HKMCP-Hub-Windows-x64.msi) and open it.
2. The file is not signed with a commercial certificate, so Windows may show a SmartScreen warning. Choose **More info**, then **Run anyway**.
3. In the Start menu, right-click **HKMCP Hub** and choose **Run as administrator**. This is only needed for the first setup, because only administrators may read the setup code.

To reach the hub from other computers, allow the port once, in PowerShell opened as administrator:

```
New-NetFirewallRule -DisplayName "HKMCP Hub" -Direction Inbound -Protocol TCP -LocalPort 8030 -Action Allow -Profile Private,Domain
```

### macOS

In the Terminal app:

```
curl -fLO https://github.com/hazemhak/hkmcp-hub/releases/latest/download/install.sh
sudo bash install.sh --url https://github.com/hazemhak/hkmcp-hub/releases/latest/download
```

The script downloads the program, checks it, and installs it as a background service that starts with the Mac. The end of
the output shows the address for the first setup. To see it again: `sudo hkmcp-hub open`.

The program is not signed with an Apple developer certificate. The script takes care of that, but if you download
`HKMCP-Hub-macOS` in a browser and open it yourself, macOS refuses it.

### Other Linux systems

```
curl -fLO https://github.com/hazemhak/hkmcp-hub/releases/latest/download/install.sh
sudo bash install.sh --url https://github.com/hazemhak/hkmcp-hub/releases/latest/download
```

It works like the package, on Intel, AMD and 64-bit ARM. Alpine Linux and systems without systemd need [Docker](#docker).

### Docker

The image is for Intel, AMD and 64-bit ARM.

```
mkdir hkmcp-hub && cd hkmcp-hub
curl -fLO https://github.com/hazemhak/hkmcp-hub/releases/latest/download/docker-compose.yml
docker compose up -d
docker compose logs hkmcp-hub
```

The log shows the setup address. From another computer, replace `localhost` in it with the address of the Docker machine.
On a NAS, use the same `docker-compose.yml` in its container app, such as a project in Synology's Container Manager.
The image includes Node.js and uv. MCP servers that need Docker themselves cannot run inside it.

### Check a download

Each release has a `SHA256SUMS` file. Put it next to the download and run `sha256sum -c SHA256SUMS --ignore-missing`. The install script does this by itself.

## First steps

1. **Open the setup address** that the installer or the log showed, and create the administrator account. Later the
   dashboard is at `http://<your server>:8030`.
2. **Add tools.** Use any of these:
   - **Services Library**: find a service and press **Connect**. Services marked *Just sign in* only need your login.
     Those marked *One-time setup*, such as Google and Slack, first need a client ID from the provider. The page shows the steps.
   - **MCP Marketplace**: pick a server and press **Install**.
   - **MCP Servers**: press **Add a server** for your own, or **Import** to take over the list from another client.
   - **SSH Manager** and **Windows Manager**: turn one on and add a machine. See [docs/MANAGERS.md](docs/MANAGERS.md).
3. **Try them** in **MCP Playground**.
4. **Connect your assistant.** Open **Groups and Endpoints** and press **Connect a client**. The hub writes the
   configuration for you.

| Client | Signs in with |
|---|---|
| Claude Code, Cursor, VS Code | API key or OAuth |
| Claude on the web, desktop and phone | OAuth. Needs a public https address |
| ChatGPT | OAuth. Needs a public https address |
| Hermes Agent | API key |
| Any other client for Streamable HTTP | The header `Authorization: Bearer <key>` |

**Claude connects but sees no tools?** It was approved as *Read-only*, and no tool is confirmed as read-only yet. Open
**Connections**, press **Allow all tools** at the app, and start a new chat.

## Your own https address

Claude and ChatGPT connect from the internet, and a few services only accept a hub with a public https address. There are three ways:

| | You need |
|---|---|
| **Tailscale Funnel** | A free Tailscale account. No domain, no open port |
| **Cloudflare Tunnel** | A domain that uses Cloudflare. No open port |
| **Your own reverse proxy** | A domain, and ports 80 and 443 open on your router |

For the first two, open **Tailscale** or **Cloudflare Tunnel** in the menu. On Ubuntu the hub sets them up for you.
For Windows, macOS, Docker and other Linux see [docs/SECURE-ACCESS.md](docs/SECURE-ACCESS.md).

For a reverse proxy, Caddy is the shortest. It also gets the certificate:

```
hub.example.com {
    reverse_proxy 127.0.0.1:8030
}
```

Then open **Settings**, **Network** and set:

- **Public address**: `https://hub.example.com`
- **Reverse proxies to trust**: the address of the proxy, such as `127.0.0.1`

For nginx and other proxies see [CONFIGURATION.md](CONFIGURATION.md#https). Do not open port 8030 itself to the internet.

## Update

Your data stays in every case. Before a new version changes the database, the hub saves a copy of it. A backup from
**Backup and Restore** before an update is still a good habit.

| Installed with | How to update |
|---|---|
| Ubuntu, Debian, Raspberry Pi | Run the two [install commands](#ubuntu-debian-and-raspberry-pi) again. Delete the old file first, or `wget` saves the new one under another name |
| Windows | Download the new [`.msi`](https://github.com/hazemhak/hkmcp-hub/releases/latest/download/HKMCP-Hub-Windows-x64.msi) and open it |
| macOS, other Linux | Run the two install commands again |
| Docker | In the `hkmcp-hub` folder: `docker compose pull`, then `docker compose up -d` |

**From 0.9.0 or older on Ubuntu:** install the `.deb` package as above, because it also brings the system service that the Tailscale
and Cloudflare Tunnel pages use.

**System Updates** in the dashboard tells you when there is a new version. Press **Check now**, or turn on *Look for new
versions* in **Settings**, **Updates**. From 0.11.2 on, releases are signed and **Update now** installs them.
If you have an older version, install 0.11.2 or newer by hand once. [CONFIGURATION.md](CONFIGURATION.md#signed-updates) explains how that works.

To see your version: `hkmcp-hub --version`, or the bottom of the dashboard's menu.

## Back up and move

Open **Backup and Restore**, create a backup with a passphrase, and download it. Keep the passphrase: without it the
backup cannot be opened on another computer. To move, install the hub on the new computer, upload the backup there and choose
**Restore**. Backups from Linux and Windows work on both.

## Commands

Use `sudo` on Linux and macOS, and an administrator terminal on Windows.

| Command | |
|---|---|
| `hkmcp-hub status` | Is it running, where, and with which version |
| `hkmcp-hub start`, `stop`, `restart` | Control the service |
| `hkmcp-hub open` | Open the dashboard, or show the setup address |
| `hkmcp-hub backup --output file.hkbak` | Write an encrypted backup |
| `hkmcp-hub restore file.hkbak` | Restore one |
| `hkmcp-hub reset-password <name>` | New password, and two-factor sign-in off |
| `hkmcp-hub reset-network` | Back to port 8030 without HTTPS |

## Remove

| Installed with | Keep the data | Delete the data too |
|---|---|---|
| Ubuntu, Debian | `sudo apt remove hkmcp-hub` | `sudo apt purge hkmcp-hub` |
| Windows | **Settings**, **Apps**, HKMCP Hub, **Uninstall** | Then delete `C:\ProgramData\HKMCP-Hub` |
| macOS, other Linux | `sudo hkmcp-hub uninstall` | `sudo hkmcp-hub uninstall --purge` |
| Docker | `docker compose down` | `docker compose down --volumes` |

## Help

| Problem | What to do |
|---|---|
| The dashboard does not open | Try `http://localhost:8030` on the machine itself. If that works, the firewall blocks the port |
| No setup code | `sudo hkmcp-hub open` |
| An app does not see the SSH or Windows tools | Turn the manager on in its own page, then let the app read its tool list again. In ChatGPT: *Refresh* on the connector |
| Forgotten password | `sudo hkmcp-hub reset-password <name>` |
| Wrong network settings | Wait 60 seconds and they go back, or run `sudo hkmcp-hub reset-network` |
| The page after a service's login does not load | Expected without an https address. Copy its whole address into the hub |

More answers are in [TROUBLESHOOTING.md](TROUBLESHOOTING.md). Still stuck? Open an
[issue](https://github.com/hazemhak/hkmcp-hub/issues), and leave out passwords, keys and tokens.

## Good to know

- An MCP server you install is software you trust. Read [SECURITY.md](SECURITY.md) for what the hub protects and what it does not.
- The entries in the Services Library were checked against the providers' public information. Not every login was tried
  with a real account, and a provider can still refuse the hub. The library marks the ones where that is likely.

## Documents

| | |
|---|---|
| [INSTALLATION.md](INSTALLATION.md) | Install, update and remove in detail |
| [CONFIGURATION.md](CONFIGURATION.md) | Every setting, HTTPS, reverse proxies, clients |
| [SECURITY.md](SECURITY.md) | What is protected, how, and what is not |
| [TROUBLESHOOTING.md](TROUBLESHOOTING.md) | When something does not work |
| [API.md](API.md) | The management API |
| [ARCHITECTURE.md](ARCHITECTURE.md) | How it is built |
| [BUILD.md](BUILD.md) | Build and test it yourself |
| [docs/MANAGERS.md](docs/MANAGERS.md) | SSH Manager and Windows Manager: permissions, approvals, connecting apps |
| [docs/SSH-MANAGER.md](docs/SSH-MANAGER.md), [docs/WINDOWS-MANAGER.md](docs/WINDOWS-MANAGER.md) | Add a Linux server or a Windows computer, step by step |
| [docs/COMPUTER-USE.md](docs/COMPUTER-USE.md) | Computer Use Manager: connect a Windows 10 or 11 computer, limits, what it cannot do |
| [docs/SECURE-ACCESS.md](docs/SECURE-ACCESS.md) | Tailscale and Cloudflare Tunnel: a secure https address, with or without a domain |
| [docs/PERFORMANCE.md](docs/PERFORMANCE.md) | Measured speed and memory |
| [DEVELOPMENT-STATUS.md](DEVELOPMENT-STATUS.md) | State of the computer use agent, for whoever goes on with it |
| [CHANGELOG.md](CHANGELOG.md), [ROADMAP.md](ROADMAP.md), [TASKS.md](TASKS.md) | What changed, what may come, what was tested |

License: [MIT](LICENSE).
