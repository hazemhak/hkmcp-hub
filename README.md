# HKMCP Hub

**One address for all your MCP servers.**

HKMCP Hub is a program you run on your own computer or server. It connects to many MCP servers and online services,
and offers their tools to assistants such as Claude, ChatGPT, Cursor, VS Code and Hermes Agent through a single address.
You manage it in a web dashboard, in English or Arabic.

[**Download the latest release**](https://github.com/hazemhak/hkmcp-hub/releases/latest) ·
[Install](#install) · [First steps](#first-steps) · [Set up each service](#set-up-each-service) · [Update](#update) · [Help](#help) · [What changed](CHANGELOG.md)

![The Overview page: six servers online, 43 tools, and charts of requests and response times](docs/images/overview.webp)

## What it does

- **Services Library.** 235 online services in 14 categories, such as Gmail, Notion, GitHub, TickTick, Trello and Shopify. You sign in on the service's own login page. One Google sign-in covers all the Google services you tick.
- **Marketplace.** The official MCP Registry, kept up to date and searchable without internet. Optional npm, GitHub, Docker and private registries. Nothing runs before an administrator approves the exact command.
- **Gateway.** Local programs, npx, uvx, Docker, remote servers (Streamable HTTP and the older HTTP+SSE), REST APIs and OpenAPI documents. Requests go straight to the right server. No AI model sits in between.
- **SSH Manager and Windows Manager.** Look after Linux servers, NAS, Raspberry Pi and Windows computers from the dashboard, and let AI apps help within limits you set. Every machine starts with *look, not touch*, and risky steps wait for your approval. For a Linux server you trust to an app completely, one switch gives it [full control](docs/MANAGERS.md#full-control-of-one-machine). Nothing is installed on the other machines. [How to start](docs/MANAGERS.md)
- **VMware ESXi.** Virtual machines, storage, networks and snapshots of standalone hosts, without vCenter. The screen of each machine opens in the dashboard, also on a phone. New Ubuntu, Debian, Rocky, AlmaLinux and Windows Server machines install themselves from one sentence. Whole machines are backed up to a NAS. [How to start](docs/ESXI.md)
- **Synology NAS.** Storage and health, files, containers and Compose projects, backups, users, cameras, Drive and downloads. The hub asks each NAS what it can do. [How to start](docs/SYNOLOGY.md)
- **You decide which devices AI apps see.** Each server, computer, host and NAS has a switch *Allow MCP Access*, off at the start, and one page for all of them. [More](docs/MANAGERS.md#which-devices-ai-apps-may-use)
- **Computer Use Manager.** AI apps see and use your Windows 10 and 11 computers: programs, mouse, keyboard, Chrome and Edge, a whole task in one call. You set the limits, watch live, take over, and stop everything with Ctrl+Alt+F12. The hub can also unlock a locked computer or sign an account in after a restart, once you set that up. A small program on the computer does the work, and you can chat or talk with it there, also without the hub. [How to start](docs/COMPUTER-USE.md)
- **Work over several devices.** One check of all devices, files from any device to any other, and copies of servers and whole virtual machines on a NAS. [More](docs/MANAGERS.md#work-over-several-devices)
- **Terminals.** Full terminals on your Linux servers, in the browser and as many as you like, for programs such as mc, htop, vim and tmux. Each can keep running when you close the browser. [More](docs/SSH-MANAGER.md#terminal)
- **Remote Desktop.** The whole desktop of your Windows computers in the browser, also on a phone, without opening a port. [More](docs/WINDOWS-MANAGER.md#remote-desktop)
- **Tailscale and Cloudflare Tunnel.** Give the hub a secure `https` address without opening a port. With Tailscale Funnel you need no domain. On Ubuntu the dashboard installs and manages both, and shows all your Tailscale devices. On other systems it explains the steps. [How to start](docs/SECURE-ACCESS.md)
- **Endpoints.** As many addresses as you like, such as `/mcp/home` or `/mcp/research`, each with its own tools, users and limits. For your devices, apps see a short list of grouped tools, the full list, or the ones you tick. [More](docs/MANAGERS.md#compact-full-and-custom-mode)
- **Security.** Accounts and roles, two-factor sign-in, API keys, OAuth, encrypted credentials, an audit log, and read-only access that only includes tools an administrator confirmed.
- **Operation.** Runs as a service on Linux, Windows and macOS, or in Docker. Encrypted backups, usage charts, live logs, and network changes that undo themselves if you cannot reach the new address.

### New in the latest versions

| Version | |
|---|---|
| 0.17 | Remote Desktop for Windows computers, and the screens of ESXi machines, in the dashboard |
| 0.16 | Sign-in from the hub on a Windows computer where nobody is signed in, and zoom in the live view |
| 0.15 | VMware ESXi, Synology NAS, work over several devices, and the switch *Allow MCP Access* for each device |
| 0.14 | Remote unlock, and chat and voice in the Windows agent |

Everything else is in [CHANGELOG.md](CHANGELOG.md).

## Screenshots

Version 0.17.0, with example servers and devices.

| Services Library | Marketplace |
|---|---|
| ![Your own devices and online services in categories](docs/images/library.webp) | ![The server catalog with categories and filters](docs/images/marketplace.webp) |
| **SSH Manager** | **Terminal** |
| ![One Linux server with its connection, processor, memory and switches for AI apps](docs/images/ssh.webp) | ![The file manager mc in a terminal in the browser](docs/images/terminal.webp) |
| **Windows Manager** | **Computer Use Manager** |
| ![One Windows computer with its connection, processor, memory and system](docs/images/windows.webp) | ![Switches for what AI apps may do on a computer, such as mouse, keyboard and programs](docs/images/computer-use.webp) |
| **VMware ESXi**, the screen of a machine | **Synology NAS** |
| ![The console of a virtual machine in the dashboard](docs/images/esxi-screen.webp) | ![A NAS with its load, a warning about a drive, its model and system](docs/images/synology.webp) |
| **Device Access** | **Tailscale** |
| ![A list of devices, each with a switch for AI apps, its state and permissions](docs/images/devices.webp) | ![A list of four devices with address, system and state](docs/images/tailscale.webp) |
| **Playground** | **Connect a client** |
| ![A tool that was run, with its result](docs/images/playground.webp) | ![Ready-made configuration for Claude Code](docs/images/connect.webp) |
| **Arabic and dark** | |
| ![The Services Library in Arabic with the dark theme](docs/images/arabic.webp) | |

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

Version 0.18.0 is for these systems only. The links for the others below lead to version 0.17.0.

### Windows

1. Download [HKMCP-Hub-Windows-x64.msi](https://github.com/hazemhak/hkmcp-hub/releases/download/v0.17.0/HKMCP-Hub-Windows-x64.msi) and open it.
2. The file is not signed with a commercial certificate, so Windows may show a SmartScreen warning. Choose **More info**, then **Run anyway**.
3. In the Start menu, right-click **HKMCP Hub** and choose **Run as administrator**. This is only needed for the first setup, because only administrators may read the setup code.

To reach the hub from other computers, allow the port once, in PowerShell opened as administrator:

```
New-NetFirewallRule -DisplayName "HKMCP Hub" -Direction Inbound -Protocol TCP -LocalPort 8030 -Action Allow -Profile Private,Domain
```

### macOS

In the Terminal app:

```
curl -fLO https://github.com/hazemhak/hkmcp-hub/releases/download/v0.17.0/install.sh
sudo bash install.sh --url https://github.com/hazemhak/hkmcp-hub/releases/download/v0.17.0
```

The script downloads the program, checks it, and installs it as a background service that starts with the Mac. The end of
the output shows the address for the first setup. To see it again: `sudo hkmcp-hub open`.

The program is not signed with an Apple developer certificate. The script takes care of that, but if you download
`HKMCP-Hub-macOS` in a browser and open it yourself, macOS refuses it.

### Other Linux systems

```
curl -fLO https://github.com/hazemhak/hkmcp-hub/releases/download/v0.17.0/install.sh
sudo bash install.sh --url https://github.com/hazemhak/hkmcp-hub/releases/download/v0.17.0
```

It works like the package, on Intel, AMD and 64-bit ARM. Alpine Linux and systems without systemd need [Docker](#docker).

### Docker

The image is for Intel, AMD and 64-bit ARM.

```
mkdir hkmcp-hub && cd hkmcp-hub
curl -fLO https://github.com/hazemhak/hkmcp-hub/releases/download/v0.17.0/docker-compose.yml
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
2. **Turn on what you need.** [Set up each service](#set-up-each-service) has all steps, also those on the other computers.
3. **Try the tools** in **MCP Playground**.
4. **[Connect your AI app](#connect-an-ai-app)**, such as Claude or ChatGPT.

## Set up each service

Turn on only what you need. This is what each one needs before it works:

| Service | Prepare first |
|---|---|
| [Services Library](#services-library) | An account at the service. For Google, Slack, GitHub and a few others also a client ID |
| [MCP Marketplace and own servers](#mcp-marketplace-and-your-own-servers) | Node.js, uv or Docker on the hub's computer, if the server uses it |
| [SSH Manager and terminals](#ssh-manager-and-terminals) | An SSH server on the Linux machine or NAS |
| [Windows Manager](#windows-manager) | OpenSSH Server on the Windows computer |
| [Remote Desktop](#remote-desktop) | The computer in the Windows Manager, and Windows Pro, Enterprise, Education or Server. Not Home |
| [VMware ESXi](#vmware-esxi) | An account on the host. Not the free licence, if apps should change something |
| [Synology NAS](#synology-nas) | An account in DSM, in the group *administrators* for everything but files |
| [Computer Use Manager](#computer-use-manager) | An `https` address for the hub, and the agent on a Windows 10 or 11 computer |
| [Tailscale](#tailscale) | A free Tailscale account |
| [Cloudflare Tunnel](#cloudflare-tunnel) | A domain that uses Cloudflare |
| [Claude, ChatGPT and other AI apps](#connect-an-ai-app) | An API key, or a public `https` address |

### Services Library

**Services marked *Just sign in*:**

1. Open **Services Library**, find the service and press **Connect**, then **Go to sign-in**.
2. Sign in on the service's own page and allow access. You come back to the hub, and its tools are ready.

**Services marked *One-time setup*** (Google, Slack, GitHub, Asana, HubSpot, Dropbox, Box, Canva, Zoom, Microsoft 365) want to know your hub first:

1. Press **Connect**. The window shows the steps for this service and a **Return address**.
2. Open the provider's page from there, create the app or client, and enter the return address exactly as shown.
3. Copy the **Client ID** and **Client secret** into the hub and press **Go to sign-in**.

**Google** is one entry for Gmail, Calendar, Drive and the others. Tick the ones you want. The link in the window opens Google's setup, which
also turns the services on. You do this once for all of them.

**The page after the login does not load?** That is expected when you open the hub at an address such as `http://192.168.1.21:8030`.
Copy the whole address of that page and paste it into the hub.

Services marked *Needs a domain and https* work only after you gave the hub [its own https address](#your-own-https-address).

### MCP Marketplace and your own servers

1. Install what the server needs, on the computer the hub runs on and for all users: [Node.js](https://nodejs.org) for `npx`,
   [uv](https://docs.astral.sh/uv/getting-started/installation/) for `uvx`, [Docker](https://docs.docker.com/get-started/get-docker/) for `docker`.
   Remote servers need nothing. The hub's Docker image already has Node.js and uv.
2. Open **MCP Marketplace**, choose a server and press **Install**. Fill in the keys it asks for, press **Review**, read the command, and press **Approve and install**.
3. For a server that is not in the catalog, open **MCP Servers** and press **Add a server**: a local program, a remote address, or a REST API.
   Press **Test connection**, then **Add server**. **Import** takes over the list from Claude, Cursor or VS Code.

For a server in your home network, turn on **Allow private network addresses** in its settings.

### SSH Manager and terminals

For Linux servers, Raspberry Pi and NAS. Nothing but SSH is needed on them.

**1. Turn on SSH on the other machine.** On Ubuntu, Debian and Raspberry Pi OS:

```
sudo apt update && sudo apt install -y openssh-server
sudo systemctl enable --now ssh
```

With the Ubuntu firewall also `sudo ufw allow OpenSSH`. On a **Synology**: **Control Panel**, **Terminal & SNMP**, *Enable SSH service*, and for files
**Control Panel**, **File Services**, **FTP**, *Enable SFTP service*. Use an account of the *administrators* group.

**2. Add it to the hub.**

1. Open **SSH Manager**, press **Turn on**, then **Add server** in the tab **Servers**.
2. Enter a name, the IP address, the user name, and the password or key. Press **Test Connection**.
3. The hub shows a fingerprint. Compare it with the one on the other machine, tick the box and press **Trust this key**:
   ```
   for k in /etc/ssh/ssh_host_*_key.pub; do ssh-keygen -lf $k; done
   ```
4. Press **Save and Connect**.
5. If AI apps should use it, turn on **Allow MCP Access**. It is off at the start.

**3. Open a terminal.** Choose the server and its tab **Terminal**. Only administrators of the hub have it.

**4. Decide what AI apps may do**, with **Permissions** on the server's page. At first they can only look.

Sign in with a key, `sudo`, other ports: [docs/SSH-MANAGER.md](docs/SSH-MANAGER.md).

### Windows Manager

For Windows 10 (version 1809 or newer), 11, and Server 2019 or newer. The hub reaches them through OpenSSH Server, which is a part of Windows.

**1. Install OpenSSH Server on the Windows computer.** Right-click **Start**, open **Terminal (Admin)**, on Windows 10 **Windows PowerShell (Admin)**, and run:

```powershell
Add-WindowsCapability -Online -Name OpenSSH.Server~~~~0.0.1.0
Start-Service sshd
Set-Service sshd -StartupType Automatic
```

The first line can take some minutes, because Windows downloads it from Windows Update. Then check:

```powershell
Get-Service sshd
```

It has to say **Running**.

<details>
<summary>Without commands, in the Windows settings</summary>

1. Open **Start**, type *Optional features* and open it.
2. Press **View features**, on Windows 10 **Add a feature**. Search for **OpenSSH Server** and install it. You need the *Server*, not the *Client*.
3. Open **Start**, type *Services* and open the app. Double-click **OpenSSH SSH Server**, set **Startup type** to **Automatic**, press **Start**, then **OK**.

</details>

On Windows Server 2025 it is installed already. Run only the second and third line.

**2. Check the network.** In **Settings**, **Network & internet**, your network must be a **Private network**. On a public one, the Windows 11 firewall blocks SSH.

**3. Find the user name.** Run `whoami`. The name is the part after the `\`. The password is the one of the Windows account, not the PIN.
Use an administrator account if the hub should change services, updates or software.

**4. Add it to the hub.**

1. Open **Windows Manager**, press **Turn on**, then **Add computer** in the tab **Computers**.
2. Enter a name, the IP address (`ipconfig` shows it), the user name and the password. Press **Test and detect system**.
3. The hub shows a fingerprint. Compare it with the one on the Windows computer, in PowerShell as administrator, tick the box and press **Trust this key**:
   ```powershell
   Get-ChildItem $env:ProgramData\ssh\ssh_host_*_key.pub | ForEach-Object { ssh-keygen -lf $_ }
   ```
4. Press **Save and Connect**.
5. If AI apps should use it, turn on **Allow MCP Access**. It is off at the start.

**5. Decide what AI apps may do**, with **Permissions** on the computer's page. At first they can only look.

| Problem | What to do |
|---|---|
| `Add-WindowsCapability` shows an error, such as `0x800F0954` | Windows cannot download it. Turn Windows Update on. In a company, updates often come from its own server: ask its administrator |
| *Connection refused* | `Get-Service sshd` must say *Running* |
| *Connection timeout* | The network is *Public*, another firewall blocks port 22, or the computer sleeps |
| *Authentication failed* with a Microsoft account | [Make a local account for the hub](docs/WINDOWS-MANAGER.md#2-choose-the-account) |
| The antivirus stops it | [Allow the one script of the hub](docs/WINDOWS-MANAGER.md#the-hubs-script-and-your-antivirus) |

**The hub's own computer**, when the hub runs on Windows, needs no OpenSSH: choose the connection type *This computer, where the hub runs*.
More: [docs/WINDOWS-MANAGER.md](docs/WINDOWS-MANAGER.md).

### Remote Desktop

The whole desktop of a Windows computer in the browser, also on a phone. Only administrators of the hub have it, and AI apps do not.
The computer must be in the [Windows Manager](#windows-manager) first. Its port 3389 can stay closed.

1. Open the computer in **Windows Manager**, its tab **Remote Desktop**, and press **Set up Remote Desktop**.
2. Press **Check the computer**. If Remote Desktop is off there, press **Turn on there**. This needs an SSH account that is an administrator.
3. Choose the Windows account. For a Microsoft account enter its e-mail address and its password. A PIN does not work.
4. Turn on **Allow Remote Desktop in the hub**, press **Save**, then **Open the desktop**.

While you are connected, the computer's own screen shows the sign-in page. More: [docs/WINDOWS-MANAGER.md](docs/WINDOWS-MANAGER.md#remote-desktop).

### VMware ESXi

For standalone hosts, made for ESXi 6.7. Nothing is installed on the host, and SSH can stay off.

1. On the host's web page make an account for the hub: **Host**, **Manage**, **Security & users**, **Users**, **Add user**. Then give it a role in **Host**,
   **Actions**, **Permissions**: *Read-only* to look, *Administrator* for changes and installations.
2. In the hub open **Services Library** and press **Add Service** at **VMware ESXi**.
3. Enter the address, the account and the password. The port is 443. Press **Test and detect system**.
4. Compare the fingerprint of the certificate with the one on the host's screen (*View support information*), tick the box and press **Trust this certificate**. Then **Save and Connect**.
5. If AI apps should use it, turn on **Allow MCP Access**, and choose what they may do with **Permissions**. At first they can only look.
6. To see and use the screens of its machines, turn on **Screens of the virtual machines** on the host's page. Then choose **Screen** in the menu of a machine.

With the free licence the host only allows looking. New machines, backups, limits: [docs/ESXI.md](docs/ESXI.md).

### Synology NAS

For DSM 7 and 6.2. No package and no SSH is needed.

1. In DSM make an account for the hub: **Control Panel**, **User & Group**, **Create**. Put it in the group *administrators*, unless files are enough.
2. In the hub open **Services Library** and press **Add Service** at **Synology NAS**.
3. Enter the address, the account and the password. The port is 5001. Press **Test and detect system**.
4. If the hub shows a fingerprint, compare it with the one of the certificate in your browser, tick the box and press **Trust this certificate**. Then **Save and Connect**.
5. If the account uses 2-factor authentication, enter one code of the authenticator app.
6. If AI apps should use it, turn on **Allow MCP Access**, and choose what they may do with **Permissions**. At first they can only look.

What works and what does not: [docs/SYNOLOGY.md](docs/SYNOLOGY.md).

### Computer Use Manager

AI apps see the screen and use mouse and keyboard. It needs 64-bit Windows 11, or Windows 10 from version 2004 on, and a small program there, the agent. OpenSSH is not needed for it.

1. Give the hub an [https address](#your-own-https-address). The agent connects over nothing else, except on the hub's own computer.
   Behind your own reverse proxy, [pass on WebSockets](CONFIGURATION.md#https). On a Synology that is **Custom Header**, **Create**, **WebSocket** in the proxy's entry.
2. In the dashboard open **Computer Use Manager** and press **Turn on**.
3. On the Windows computer, open the same page and its tab **Agent Downloads**. Download `HKCUA-Setup-x64.exe` and run it.
   If Windows does not know the publisher, choose **More info**, then **Run anyway**.
4. In the dashboard press **Add a computer**. It shows the hub address and a code for 10 minutes.
5. Enter both in the window of the agent and press **Connect**.
6. Turn on **Allow MCP Access** if AI apps should use it, and look through the tab **Permissions**. **Ctrl+Alt+F12** on the computer stops everything at once.

You can also [chat or talk with the agent](docs/COMPUTER-USE.md#chat-and-talk-without-a-hub) at the computer itself, even without the hub.

A locked screen can be unlocked from the hub, and accounts can be signed in, also after a restart, when you [set that up](docs/COMPUTER-USE.md#sign-in-from-the-hub). More: [docs/COMPUTER-USE.md](docs/COMPUTER-USE.md).

### Tailscale

Gives the hub an `https` address without a domain. On **Ubuntu** with the `.deb` package the hub does the work:

1. Make a free account at [tailscale.com](https://tailscale.com).
2. Open **Tailscale** in the dashboard and press **Install Tailscale**, then **Sign in with the browser**.
3. In the tab **Secure address** turn on **In my Tailscale network** for your own devices. For Claude and ChatGPT also turn on
   **Also on the internet (Tailscale Funnel)**. The first time, Tailscale asks you to allow it: open the link, allow it, and press the switch again.
4. When the address shows *Works*, press **Use as the hub's public address**.
5. Your phone and other computers need Tailscale too, with the same account, unless you turned on Funnel.

On **Windows, macOS, Docker and other Linux**, [install Tailscale](https://tailscale.com/download) yourself on the hub's computer, sign in, and run there one of these:

```
tailscale serve --bg 8030
tailscale funnel --bg 8030
```

The first is for your own devices, the second for everyone. Then enter the address it shows in **Settings**, **Network** as **Public address**,
and [the proxies to trust](docs/SECURE-ACCESS.md#docker-windows-and-macos).

With Funnel everyone can open the sign-in page. Turn on two-factor sign-in in your account first.

### Cloudflare Tunnel

Gives the hub an `https` address on your own domain. On **Ubuntu** with the `.deb` package:

1. Your domain must [use Cloudflare](https://developers.cloudflare.com/dns/zone-setups/full-setup/setup/). A free plan is enough.
2. Open **Cloudflare Tunnel** in the dashboard and press **Install cloudflared**.
3. [Create an API token](https://dash.cloudflare.com/profile/api-tokens) with *Account, Cloudflare Tunnel, Edit* and *Zone, DNS, Edit* for your domain. Paste it and press **Save and check**.
4. Choose a name such as `hub` and your domain, and press **Make the tunnel**.
5. When the address shows *Works*, press **Use as the hub's public address**.

On other systems, make the tunnel at Cloudflare and let it lead to `http://localhost:8030`. The steps after that are the same as
[for Tailscale](docs/SECURE-ACCESS.md#docker-windows-and-macos).

### Connect an AI app

Open **Groups and Endpoints**, press **Connect a client** and choose the app. The hub shows the finished steps with your address. In short:

| App | Steps |
|---|---|
| Claude (web, desktop, phone) | **Settings**, **Connectors**, add a custom connector with the hub's address, **Connect**, sign in to the hub and approve |
| ChatGPT | On chatgpt.com open **Plugins**, press plus, add a custom MCP server with the hub's address and OAuth, sign in to the hub and approve |
| Claude Code | `claude mcp add --transport http hkmcp <address> --header "Authorization: Bearer <key>"` |
| Cursor, VS Code, Hermes Agent | Press **Create a key**, then copy the shown text into the file the hub names |
| Any other client for Streamable HTTP | The address, and the header `Authorization: Bearer <key>` |

Claude and ChatGPT come from the internet, so they need a [public https address](#your-own-https-address). The others also work in your home network.

**The app sees no tools?** It was approved as *Read-only*, and no tool is confirmed as read-only yet. Open **Connections**, press
**Allow all tools** at the app, and start a new chat. After you turn on a manager, let the app read its tool list again. In ChatGPT that is **Refresh** on the connector.

## Your own https address

Claude and ChatGPT connect from the internet, and a few services only accept a hub with a public https address. There are three ways:

| | You need |
|---|---|
| [**Tailscale Funnel**](#tailscale) | A free Tailscale account. No domain, no open port |
| [**Cloudflare Tunnel**](#cloudflare-tunnel) | A domain that uses Cloudflare. No open port |
| **Your own reverse proxy** | A domain, and ports 80 and 443 open on your router |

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
| Windows | Download the new [`.msi`](https://github.com/hazemhak/hkmcp-hub/releases/download/v0.17.0/HKMCP-Hub-Windows-x64.msi) and open it |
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
- VMware ESXi and Synology NAS were tested with simulators, not with real devices, and Remote Desktop with Windows Server 2022, not with Windows 10 or 11.
  Start with permissions that only look. [TASKS.md](TASKS.md#tested) lists what was tested.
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
| [docs/MANAGERS.md](docs/MANAGERS.md) | All services for your devices: which ones AI apps may use, permissions, approvals, tool modes, connecting apps |
| [docs/SSH-MANAGER.md](docs/SSH-MANAGER.md), [docs/WINDOWS-MANAGER.md](docs/WINDOWS-MANAGER.md) | Add a Linux server or a Windows computer, step by step |
| [docs/ESXI.md](docs/ESXI.md), [docs/SYNOLOGY.md](docs/SYNOLOGY.md) | Add an ESXi host or a Synology NAS, what works and what does not |
| [docs/COMPUTER-USE.md](docs/COMPUTER-USE.md) | Computer Use Manager: connect a Windows 10 or 11 computer, limits, what it cannot do |
| [docs/SECURE-ACCESS.md](docs/SECURE-ACCESS.md) | Tailscale and Cloudflare Tunnel: a secure https address, with or without a domain |
| [docs/PERFORMANCE.md](docs/PERFORMANCE.md) | Measured speed and memory |
| [DEVELOPMENT-STATUS.md](DEVELOPMENT-STATUS.md) | State of the computer use agent, for whoever goes on with it |
| [CHANGELOG.md](CHANGELOG.md), [ROADMAP.md](ROADMAP.md), [TASKS.md](TASKS.md) | What changed, what may come, what was tested |

License: [MIT](LICENSE). The screens of virtual machines are shown with [noVNC](https://github.com/novnc/noVNC), which has the MPL 2.0 licence.
