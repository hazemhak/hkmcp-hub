# API

The dashboard uses only this API, so everything it does can be automated.

The full, current description is OpenAPI 3.1 at `/api/v1/openapi.json`. It is made from the same definitions as the routes.
Import it into Postman, Insomnia or a code generator.

## Addresses

| | |
|---|---|
| `/mcp`, `/mcp/<endpoint>` | MCP over Streamable HTTP. Use `Authorization: Bearer <key>` or OAuth |
| `/api/v1/...` | Management API |
| `/health` | `{"status":"ok","version":"..."}`, without sign-in |
| `/.well-known/oauth-protected-resource`, `/.well-known/oauth-authorization-server` | OAuth discovery for MCP clients |

## Sign in

```
curl -c cookies -H 'content-type: application/json' \
  -d '{"username":"admin","password":"..."}' http://localhost:8030/api/v1/auth/login
```

The answer contains `csrf`. Send the cookie with every request, and `X-CSRF-Token` with every change:

```
curl -b cookies http://localhost:8030/api/v1/servers
curl -b cookies -H "x-csrf-token: $CSRF" -X POST http://localhost:8030/api/v1/servers/<id>/restart
```

API keys work only on the MCP addresses, not here. A leaked client key can therefore never change the hub.

## Groups of routes

| | Lowest role to read | To change |
|---|---|---|
| `/auth`, `/grants`, `/oauth` | Everyone, for themselves | |
| `/users` | Operator | Administrator |
| `/keys` | Viewer: own keys | Operator: own. Administrator: all |
| `/servers`, `/groups` | Viewer | Administrator. Operators turn servers on and off |
| `/tools` | Viewer | Operator: on and off. Administrator: read-only |
| `/playground` | Operator | Operator |
| `/marketplace`, `/registries`, `/updates` | Viewer | Administrator |
| `/library` | Viewer | Administrator |
| `/native`: SSH, Windows, ESXi, Synology, Infrastructure | Viewer. Connections, files, images, background work, approvals and history: operator. Credentials, apps and deployment profiles: administrator | Administrator. `/native/run` follows the permissions of the machine |
| `/devices`: Device Access | Viewer | Administrator |
| `/native/terminals`, `/native/targets/<id>/terminals` | Administrator: own terminals | Administrator |
| `/native/targets/<id>/desktop`, `.../desktop/state` | Administrator | Administrator |
| `/computers`: Computer Use Manager | Viewer. Live view and workflows: operator | Administrator. Operators pause, resume and stop |
| `/access`: Tailscale and Cloudflare Tunnel | Administrator | Administrator |
| `/overview`, `/analytics`, `/requests`, `/connections` | Viewer: own requests | |
| `/audit`, `/settings`, `/network`, `/tls`, `/backups`, `/config` | Administrator | Administrator |
| `/system` | Viewer | Administrator |

`/events` and `/logs/stream` are live streams (server-sent events). A terminal is a WebSocket at `/native/terminals/<id>/socket`,
or a stream at `/native/terminals/<id>/stream` where WebSockets do not work. The live view of a computer is a WebSocket at
`/computers/<id>/screen`. The screen of a virtual machine is opened with a request to `/native/targets/<id>/machines/<machine>/screen` and then is a
WebSocket at `/native/screens/<id>/socket`, once and within 30 seconds, for administrators. Remote Desktop of a Windows
computer is a WebSocket at `/native/targets/<id>/desktop/socket`, for administrators. Agents connect at `/computers/agent` with a token of their own.

## Errors

```
{"error": {"code": "invalid_request", "message": "Text for people"}}
```

| Status | |
|---|---|
| 400 | The request is wrong. The message says what |
| 401 | Sign in first |
| 403 | Your role or CSRF token does not allow it |
| 404 | It does not exist |
| 409 | It clashes with the current state, such as an approval that no longer matches |
| 429 | Too many requests. See `Retry-After` |
| 502 | A server or registry did not answer correctly |
