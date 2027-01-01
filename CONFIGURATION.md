# Configuration

Everything is set in the dashboard under **Settings**. Changes apply at once, without a restart.
**History** keeps the last 50 changes and can go back to any of them.

## Network

| Setting | Default | |
|---|---|---|
| Listen on address | `0.0.0.0` | `0.0.0.0` is every network. `127.0.0.1` is only this machine |
| Dashboard port | `8030` | |
| Separate MCP port | `0` | `0` uses the dashboard port |
| MCP path | `/mcp` | Endpoints are below it, such as `/mcp/home` |
| HTTPS | off | Self-signed, or your own certificate |
| Public address | empty | The address clients use from outside, such as `https://hub.example.com` |
| Reverse proxies to trust | none | Addresses whose `X-Forwarded-For` and `X-Forwarded-Proto` headers are believed |
| Allowed client addresses | anyone | For example `192.168.1.0/24` |
| Allowed browser origins | none | Web apps on other addresses that may call the hub |

**You cannot lock yourself out.** The hub opens the new address and keeps the old one open. If you do not press
**Keep settings** at the new address within 60 seconds, everything goes back. If it still goes wrong, run
`sudo hkmcp-hub reset-network`.

### HTTPS

- **At home:** choose *self-signed*. Browsers warn until you trust the certificate, and most MCP clients refuse it.
- **Without a reverse proxy:** the pages *Tailscale* and *Cloudflare Tunnel* set up an https address for you. See [docs/SECURE-ACCESS.md](docs/SECURE-ACCESS.md).
- **With a domain:** put a reverse proxy in front, which also gets a certificate for you. With Caddy:

```
hub.example.com {
    reverse_proxy 127.0.0.1:8030
}
```

Then set *Public address* to `https://hub.example.com` and *Reverse proxies to trust* to `127.0.0.1`.
With nginx, add `proxy_buffering off;` and `proxy_read_timeout 1h;` so that live answers are not held back,
and pass `Host`, `X-Forwarded-For` and `X-Forwarded-Proto`.

Terminals use WebSockets. Without them they work too, a little slower. The Computer Use Manager works only with them. To pass them on, nginx needs `proxy_http_version 1.1;`,
`proxy_set_header Upgrade $http_upgrade;` and `proxy_set_header Connection "upgrade";`. On Synology: the rule's *Custom Header*, *Create*, *WebSocket*.

ChatGPT and Claude (web, desktop, phone) connect from the internet. They need a public https address with a trusted certificate.

## Security

| Setting | Default | |
|---|---|---|
| Stay signed in for | 12 hours | |
| Sign-in attempts per minute | 10 | Per address and per user |
| Let apps sign in with OAuth | on | Needed by ChatGPT and Claude |
| Programs that servers may run | npx, node, uvx, uv, python, python3, docker | Names, or full paths to your own programs. Shells are always refused |
| Packages that may be installed | any | For example `@modelcontextprotocol/*` |
| Private networks that servers may reach | the usual home and office networks | Only for servers with *Allow private network addresses* |

## Performance

| Setting | Default |
|---|---|
| Tool names | `server__tool` for every tool |
| Requests at the same time | 512 |
| Requests that may wait | 1024. After that the hub answers "busy" |
| Requests at the same time per server | 64 |
| Largest request | 16 MB |
| Connection timeout | 60 s |
| Request timeout | 120 s |
| Stop idle servers after | 600 s |
| Remember tool lists for | 300 s |
| Check servers every | 60 s |
| Pause a server after failures in a row | 5, for 30 s |

Timeouts, parallel connections and idle time can also be set per server, under *Show advanced options*.

## Tools for AI apps

**Settings, Tools for AI apps**: Compact (the default), Full or Custom for all services with devices. Each service can have a mode of its own in its tab **Settings**.
What the modes mean: [docs/MANAGERS.md](docs/MANAGERS.md#compact-full-and-custom-mode). Which devices apps may use is set for each device, under **Device Access**.

## SSH, Windows, ESXi and Synology

In the service's own page, tab **Settings**. How they work: [docs/MANAGERS.md](docs/MANAGERS.md).

| Setting | Default |
|---|---|
| Tools for AI apps | As set for all services |
| Kinds of operations | All on, set for each service |
| Connection timeout | 10 s |
| Command timeout | 60 s |
| Keep-alive | 30 s |
| Disconnect when idle | 10 min |
| Close unused PowerShell sessions | 5 min |
| Refresh the dashboard | 15 s |
| Operations at the same time on one machine | 4 |
| Largest command output | 1 MB |
| Largest file transfer | 1 GB |
| A request for approval expires | 15 min |
| An app waits for a decision | 25 s |
| Keep the history | 90 days |

The values from *Connection timeout* on are shared by all four. Timeouts, keep-alive, idle time and the number of operations can also be set per machine.

Only for a Synology NAS, in the settings of the device:

| Setting | Default |
|---|---|
| Functions without a public guide | On |
| Pictures of cameras and photos for AI apps | Off |
| Containers with full rights | Off |
| Look for new functions every | 24 hours |

## Computer Use Manager

In its own page, tab **Settings**. What apps may do is set for each computer, in the tab **Permissions**. How it works: [docs/COMPUTER-USE.md](docs/COMPUTER-USE.md).

| Setting | Default |
|---|---|
| Tools for AI apps | As set for all services. Full Mode has a tool for each common action |
| Time limit of one request | 120 s |
| Wait for a busy computer | 30 s |
| Longest side of a screenshot | 1280 pixels |
| Quality of a screenshot | 70 % |
| A code to add a computer is valid | 10 min |

How long approvals and the history are kept is shared with the services above. On the computer itself, `HKCUA_DIR` names another folder for the agent's settings.

## Marketplace, logs, backups

| Setting | Default |
|---|---|
| Keep the catalog up to date | on, every 60 minutes |
| Update installed servers without asking | **off** |
| Show logos | on. Your browser loads them from the publishers' sites |
| Keep requests | 14 days. Statistics per hour are kept longer |
| Keep the audit log | 180 days |
| Keep log files | 14 days |
| Back up automatically | every 24 hours, last 7 kept |

Set a **passphrase for scheduled backups**, and copy backups to another place. Without a passphrase they only open on the same hub.

Optional sources are under **MCP Marketplace, Sources**. npm and GitHub list packages that call themselves MCP servers.
PyPI has no public search, so a package is looked up by its exact name. A GitHub token raises its request limit.

## Services Library

| Label | |
|---|---|
| Just sign in | Press **Connect** and sign in |
| One-time setup | The provider wants you to register the hub first. The window shows the steps and the return address to enter there |
| May refuse the hub | The provider does not say whether every app may sign in, or keeps its own list |
| Needs a domain and https | Works only when the hub has a public https address |
| Not open to this hub | The provider refuses apps that are not on its list |

**Google** is one entry for all Google services. Tick the ones you want, enter the client ID and secret the first time, and sign in once.
Their tools carry the service's name, such as `gmail_` or `calendar_`. **Choose services** at your account changes the choice later.
Google asks again only when a new service needs more permissions.

Login pages only return to an https address or to localhost. If you open the hub at an address such as `http://192.168.1.21:8030`,
the login ends on a localhost page that does not load. Copy its whole address and paste it into the hub.
The return address that you register at the provider is then `http://localhost:8030/api/v1/oauth/callback`.

## Endpoints, users and keys

A request must pass all of these:

1. The **key** or app is valid, and is allowed for this endpoint.
2. The **user** may use this endpoint, and the tool is not blocked for them.
3. The **endpoint** offers the tool, and the tool is turned on.
4. If the key, user or endpoint is **read-only**, an administrator has confirmed the tool as read-only in the Tools Explorer.

A server's own claim that a tool is read-only is shown but never trusted. If the tool's description or inputs change, the confirmation is removed.

| Role | |
|---|---|
| Viewer | Uses endpoints. Sees servers, tools and their own requests |
| Operator | Also turns servers and tools on and off, uses the playground, creates own keys, sees logs |
| Administrator | Everything |

## Clients

**Groups and Endpoints, Connect a client** writes the configuration for each client with your address and key.

| Client | Signs in with |
|---|---|
| Claude Code | Key or OAuth |
| Claude (web, desktop, phone) | OAuth. Needs a public https address |
| ChatGPT | OAuth. Needs a public https address |
| Hermes Agent | Key |
| Cursor, VS Code | Key or OAuth |
| Others | Any client for Streamable HTTP, with the header `Authorization: Bearer <key>` |

The hub connects *to* older HTTP+SSE servers. It does not offer that older transport to clients.

## Import from another client

**MCP Servers, Import** reads the `mcpServers` or `servers` JSON of Claude Desktop, Cursor, VS Code and others.
You see every command before you approve it. **Export** writes the same format, with placeholders for secrets.

## Environment variables

Only needed in special cases.

| Variable | |
|---|---|
| `HKMCP_DATA_DIR` | Data folder |
| `HKMCP_BIND`, `HKMCP_PORT` | Address and port for the very first start |
| `HKMCP_MASTER_KEY` | The encryption key as 64 hex characters, instead of the file `master.key` |
| `HKMCP_BACKUP_PASSPHRASE` | Passphrase for the `backup` and `restore` commands |

On Linux, put them in `/etc/hkmcp-hub.env`. On macOS, add them to `EnvironmentVariables` in `/Library/LaunchDaemons/hkmcp-hub.plist`,
then run `sudo hkmcp-hub restart`. Installing again resets that file.

## Signed updates

**System Updates** looks at the latest published release of the hub's GitHub repository. Drafts do not count.
**Update now** then downloads it, checks its signature, makes a backup, installs it and restarts. If the new version does
not start, the old one and its database come back.

- **Look for new versions** in **Settings, Updates** checks every hour. Installing always needs your click.
- **Signature**: the key is built into the program, so a copy built without one only tells you about new versions. See
  [BUILD.md](BUILD.md#sign-a-release).
- **Private repository**: this project is public and needs no token. For your own private copy, make a [fine-grained token](https://github.com/settings/personal-access-tokens/new) on GitHub
  for that one repository, with **Contents: Read-only**, and save it in **Settings, Updates**. It is stored encrypted and
  only sent to GitHub. When it expires, the page says so.
- **Another source**: enter another GitHub repository or the address of a `latest.json` file as the update address.

How it installs:

| | |
|---|---|
| Linux service | The hub may not replace its own program. It hands the file to `hkmcp-hub-update.service`, which runs as root only for this and checks the signature again. To forbid it: `sudo systemctl mask --now hkmcp-hub-update.path`. The page then shows the command `sudo hkmcp-hub update` |
| Windows service | Run `hkmcp-hub update` in an administrator terminal |
| macOS service | Run `sudo hkmcp-hub update` |
| Docker | Update the container |

An update replaces the program, not the package around it. `apt` and Windows therefore keep showing the version you last
installed by hand; `hkmcp-hub --version` shows the real one.
