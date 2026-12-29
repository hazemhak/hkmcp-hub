# HKMCP Hub

One address for all your MCP servers.

HKMCP Hub is a program you run on your own computer or server. It connects to many MCP servers and offers
their tools to assistants such as Claude, ChatGPT, Cursor, VS Code and Hermes Agent through a single address.
You manage it in a web dashboard, in English or Arabic.

- **Gateway.** Local programs, npx, uvx, Docker, remote servers (Streamable HTTP and the older HTTP+SSE), REST APIs and OpenAPI documents. Requests go straight to the right server. No AI model sits in between.
- **Marketplace.** The official MCP Registry, kept up to date and searchable without internet. Optional npm, GitHub, Docker and private registries. Nothing runs before an administrator approves the exact command.
- **Services Library.** Gmail, Notion, GitHub and other services with an official MCP server, in categories. You sign in on their own login page. Some, such as Google and Slack, need a one-time setup first. One Google sign-in covers all the Google services you tick.
- **Endpoints.** As many addresses as you like, such as `/mcp/home` or `/mcp/readonly`, each with its own tools, users and limits.
- **Security.** Accounts and roles, two-factor sign-in, API keys, OAuth, encrypted credentials, an audit log, and read-only access that only includes tools an administrator confirmed.
- **Operation.** One file to install. Runs as a Linux or Windows service or in Docker. Encrypted backups, network changes that undo themselves, and signed updates.

## Start

**Ubuntu or Debian**

```
sudo apt install ./HKMCP-Hub-Linux-AMD64.deb
```

Use `HKMCP-Hub-Linux-ARM64.deb` on a Raspberry Pi (64-bit).

**Windows** (10, 11 or Server): open `HKMCP-Hub-Windows-x64.msi`, then choose **HKMCP Hub** in the Start menu.

**Docker**

```
docker compose up -d --build
docker compose logs hkmcp-hub
```

Then open `http://<your server>:8030`. The first page asks for a setup code. It is part of the address that
the installer or the log prints. See [INSTALLATION.md](INSTALLATION.md) for details.

## First steps

1. Create the administrator account.
2. Open **MCP Marketplace**, pick a server and press **Install**. Or open **MCP Servers** and press **Add a server**.
   For online services such as Gmail or Notion, open **Services Library** and press **Connect**.
3. Try its tools in **MCP Playground**.
4. Open **Groups and Endpoints** and press **Connect a client**. The hub writes the configuration for your client, with a new key in it.

## What you need

A 64-bit Intel, AMD or ARM computer. The hub has no other requirements. Some MCP servers need more: those started
with `npx` need [Node.js](https://nodejs.org), those with `uvx` need [uv](https://docs.astral.sh/uv/), and those
with `docker` need Docker. The hub tells you what is missing before it installs one.

## Documents

| | |
|---|---|
| [INSTALLATION.md](INSTALLATION.md) | Install, update and remove on every system |
| [CONFIGURATION.md](CONFIGURATION.md) | Every setting, HTTPS, reverse proxies, clients |
| [SECURITY.md](SECURITY.md) | What is protected, how, and what is not |
| [TROUBLESHOOTING.md](TROUBLESHOOTING.md) | When something does not work |
| [API.md](API.md) | The management API |
| [ARCHITECTURE.md](ARCHITECTURE.md) | How it is built |
| [BUILD.md](BUILD.md) | Build and test it yourself |
| [docs/PERFORMANCE.md](docs/PERFORMANCE.md) | Measured speed and memory |
| [CHANGELOG.md](CHANGELOG.md), [ROADMAP.md](ROADMAP.md), [TASKS.md](TASKS.md) | What changed, what may come, what was tested |

License: [MIT](LICENSE).
