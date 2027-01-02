# Architecture

One Rust program serves the MCP endpoints, the management API and the dashboard, and keeps everything in one folder.

```
MCP clients ──> /mcp, /mcp/<endpoint> ─┐
Browser ──────> dashboard, /api/v1 ────┤ net: address checks, HTTPS, limits, sign-in
                                       │
                 gateway: endpoint ──> catalog ──> server ──> connection
                                                                 │
                       local program (stdio) · Streamable HTTP · HTTP+SSE · REST/OpenAPI
```

## A tool call

1. `net` checks the client address, the origin and the size, and finds the key or OAuth token.
2. `gateway/server.rs` holds the client's session. It looks the tool up in the endpoint's catalog, which already leaves out
   tools this caller may not use. The same check runs again on the call itself.
3. `gateway/upstream.rs` takes a connection to the right server, or starts one. It adds the time limit, passes progress and
   cancellation through, and counts failures. After repeated failures a server rests for a while, so callers get a quick answer.
4. The result goes back unchanged. The request log and the statistics are written in batches afterwards.

No AI model and no workflow takes part.

## Source

| Path | Holds |
|---|---|
| `src/main.rs` | Command line |
| `src/app.rs` | Shared state, startup, background work, shutdown |
| `src/net/` | Listeners, HTTPS, request screening, outgoing address rules, network changes that undo themselves |
| `src/auth/` | Passwords, sessions, two-factor sign-in, keys, the OAuth server for clients |
| `src/gateway/` | Endpoints, server connections, REST and OpenAPI tools, checks on commands, file protection for programs |
| `src/marketplace/` | Catalog sync, search, install plans and approval |
| `src/native/` | SSH Manager and Windows Manager. `ops.rs` is the one list of operations, from which tools, permissions and approvals come. `conn.rs` keeps the connections, `policy.rs` decides, `approvals.rs` asks, `terminal.rs` holds the terminals, which live on without a browser, `posix.rs` and `windows.rs` do the work, `script.rs` puts `worker.ps1` on the computer as a readable file, and it runs in the kept PowerShell session |
| `src/native/desktop/`, `src/api/desktop.rs` | Remote Desktop. `rdp.rs` is the client, built on IronRDP, with a thread for each connection. It goes through a channel of an own SSH connection. `picture.rs` finds the parts that changed and packs them as WebP or JPEG: quickly first, better when the picture stands still. A browser that is slow gets fewer pictures, never old ones. In the dashboard, `lib/desktop-link.ts` draws them and `lib/touch.ts` turns fingers into a mouse |
| `src/native/remote.rs`, `esxi/`, `synology/` | Devices with an API: one signed-in https session per device with a pinned certificate. Each has its list of operations in `tools.rs`. `esxi/console.rs` and `src/api/screens.rs` carry the screens of machines. `esxi/deploy.rs`, `answers.rs`, `iso.rs` and `images.rs` install machines, `nfc.rs` and `backup.rs` move whole disks |
| `src/native/infra.rs`, `tasks.rs`, `transfer.rs` | Work over several devices, background work that outlives a request, files that pass in pieces |
| `src/devices.rs` | The gate: which devices AI apps may use. Every service with devices asks it |
| `src/computer/` | Computer Use Manager. `link.rs` holds the connection of each agent, `rules.rs` decides, `tools.rs` has the tools for AI apps, `workflows.rs` the saved lists, `downloads.rs` the agent's files in `agent-dist/` |
| `protocol/` | The messages between hub and agent, as MessagePack. The list of actions with its checks is in `action.rs` |
| `agent/` | HKCUA, the agent for Windows 10 and 11: `exec.rs` runs actions, `uia.rs` finds elements, `browser.rs` with `page.js` drives Chrome and Edge, `input.rs` is the only place that sends mouse and keyboard, `capture.rs` and `live.rs` make pictures, `net.rs` talks to the hub, `ui.rs` is what a person sees |
| `src/api/` | The management API |
| `src/library.json` | The Services Library. Edit it to add a service; a test checks that entries are complete |
| `src/settings.rs` | All settings with checks and history |
| `src/access/` | Tailscale and Cloudflare Tunnel. `helper.rs` is the root half with its fixed list of actions (`Op`), started by `hkmcp-hub-access.socket`. `tailscale.rs` and `cloudflare.rs` read the state and talk to the providers |
| `src/backup.rs`, `src/update.rs` | Encrypted backups, restore, signed updates. On Linux the root half of an update is `update::helper` |
| `src/service/` | systemd, launchd and Windows Service |
| `migrations/` | Database changes, applied at start after a copy is saved |
| `web/` | Dashboard: React, TypeScript, Tailwind, shadcn/ui parts |
| `tests/`, `web/tests/` | Tests against the real program, with a mock MCP server in `tests/support` |

## Data folder

| | |
|---|---|
| `hub.db` | SQLite: users, settings, servers, catalog, logs |
| `master.key` | Encrypts credentials in the database. Never inside it |
| `tls/` | Certificates |
| `backups/`, `logs/` | |
| `images/` | Installation images. Not part of backups |
| `servers/<name>/`, `home/` | Working folders of the programs the hub starts |

## Decisions

- **SQLite, not a database server.** One writer at a time is enough, and there is nothing to install.
- **The catalog of an endpoint is computed once** and replaced when a server, tool or permission changes. A call needs no database query.
- **Connections are shared** between clients, unless a server is set to isolate sessions. Then every client session gets its own.
- **Commands are lists of arguments**, never text for a shell.
- **An installation is two steps.** The plan has a code computed from the exact command or address. Only that code can approve it.
- **English text is the translation key** in the dashboard. The build stops when an Arabic text is missing.
- **The services for devices are servers like any other** (`native-ssh`, `native-esxi` and so on), so endpoints, users, keys, read-only access and logs work for them without extra code. They run inside the hub's process.
- **One connection per machine.** Commands, files and the PowerShell session are channels of it. A command that may have started is never sent twice.
- **Values reach a machine as data.** On Linux they are quoted variables in a script sent through standard input, on Windows a JSON parameter. They are never joined into a command.
- **A PowerShell request runs in a runspace of its own** inside the kept session, so nothing is left over from one app for the next.
