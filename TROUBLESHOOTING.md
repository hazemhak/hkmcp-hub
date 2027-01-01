# Troubleshooting

Start with these two. Most problems say what is wrong there.

- In the dashboard: **Logs**, and the message on the server's own page.
- On the machine: `sudo hkmcp-hub status`, then `sudo journalctl -u hkmcp-hub -n 50` on Linux, the `logs` folder in `/usr/local/var/hkmcp-hub` on macOS, the `logs` folder in
  `C:\ProgramData\HKMCP-Hub` on Windows, or `docker compose logs hkmcp-hub`.

## The dashboard does not open

| Check | |
|---|---|
| Does it open on the machine itself, at `http://localhost:8030`? | If yes, the firewall blocks it. Ubuntu: `sudo ufw allow 8030/tcp`. Windows: see [INSTALLATION.md](INSTALLATION.md#windows) |
| Does the log say the address is in use? | Another program uses port 8030. Stop it, or set `HKMCP_PORT=8031` in `/etc/hkmcp-hub.env` before the first start |
| Did you change the network settings? | Wait 60 seconds, or run `sudo hkmcp-hub reset-network` |
| Docker | The number after the colon in `ports` must be the port set in the dashboard |

## I cannot sign in

- **No setup code:** run `sudo hkmcp-hub open`.
- **Forgotten password or lost two-factor device:** `sudo hkmcp-hub reset-password <name>`.
- **"Too many sign-in attempts":** wait one minute.

## A server does not start

| Message | What to do |
|---|---|
| Program not found | Install it for the whole machine. The service does not see programs in your home folder, such as Node.js from nvm |
| Not on the list of allowed programs | Add the full path in **Settings**, **Security**. Shells such as `bash` are never allowed. Give the program itself |
| Private address refused | Turn on *Allow private network addresses* for this server. The network must be in the list in **Settings**, **Security** |
| It stops at once | Its own last lines are on the server's page. Often a credential is missing |
| Cannot open a file | The service runs as user `hkmcp`, without access to home folders. Put files in `/srv` or similar and allow that user to read them |
| The first start takes long | `npx` and `uvx` download the package. Raise *Connection timeout* of the server |

## A client does not connect

| Answer | What to do |
|---|---|
| 401 | The key is wrong, expired or was turned off. Make a new one with **Connect a client** |
| 403 | The key does not belong to this endpoint, the client's address is not allowed, or a web app's address is missing in *Allowed browser origins* |
| 404 | Check the endpoint name in the address |
| 429 | Over the limit of the key or endpoint. Wait a minute or raise it |
| "the hub is busy" | More requests at once than allowed. See **Settings**, **Performance** |

- **ChatGPT and Claude on the web** need a public https address with a trusted certificate. An address such as `192.168.1.21` cannot work there.
- **Claude or another app connects but sees no tools:** it was approved as *Read-only*, and no tool is confirmed as read-only yet. Open **Connections** and press **Allow all tools** at the app, then start a new chat. In version 0.2.0, disconnect the app and connect it again with *Read-only* off.
- **A tool is missing:** check that it is on in **Tools Explorer** and part of the endpoint. A read-only endpoint only shows confirmed tools.
- **Answers arrive all at once behind a proxy:** turn off its buffering. See [CONFIGURATION.md](CONFIGURATION.md#https).

## Signing in to a service fails

| Message or sign | What to do |
|---|---|
| The page after the login does not load | Expected without a domain name. Copy its whole address into the hub |
| `redirect_uri_mismatch` or a similar message | Register exactly the return address that the hub shows for this service |
| The provider refuses the hub's address | In **Connect**, open **More options** and turn on *Return to localhost and paste the address* |
| Google asks again after 7 days | The consent screen is *External* and in *Testing*. Publish the app in Google Cloud |
| "Google refused (403)" | The services are off in the Google Cloud project that holds your client. Open the link in the message, check that this project is chosen at the top, confirm, and wait a few minutes. If they are on, sign in again and allow every permission. If that does not help, make a new client with *Use this client for an AI-powered agent* ticked |
| One Google service fails and others work | Turn that service on in your Google Cloud project. **Choose services** has a link for it |
| The sign-in expired | Finish it within ten minutes, as the same administrator who started it |

## SSH servers and terminals

Messages when connecting: [docs/SSH-MANAGER.md](docs/SSH-MANAGER.md#if-it-does-not-work). For Windows computers: [docs/WINDOWS-MANAGER.md](docs/WINDOWS-MANAGER.md),
for [ESXi](docs/ESXI.md#if-it-does-not-work), for [Synology](docs/SYNOLOGY.md#if-it-does-not-work).

| Sign | What to do |
|---|---|
| An app does not see a device | Turn on **Allow MCP Access** for it under **Device Access**. It is off for every new device |
| An app does not see the tools | The manager must be on, and its tools part of the app's endpoint. Then let the app read its tool list again, in ChatGPT with *Refresh* on the connector |
| No **Terminal** tab | Only administrators have it, and only for SSH servers |
| A terminal ended by itself | Turn on *Keep running in the background* before you close the browser. A restart of the hub ends every terminal |
| A terminal is slow behind a reverse proxy | Let the proxy pass on WebSockets. See [CONFIGURATION.md](CONFIGURATION.md#https) |

## Computers with the agent HKCUA

| | |
|---|---|
| The agent does not connect | The hub address must start with `https://`, and be the one in **Add a computer**. Behind a reverse proxy, WebSockets have to be passed on: see [CONFIGURATION.md](CONFIGURATION.md#https) |
| "The code is not valid" | Codes work once and for 10 minutes. Make a new one |
| *Locked by Windows* | Unlock it at the computer, or set up [remote unlock](docs/COMPUTER-USE.md#remote-unlock). Closing a Remote Desktop window locks it too |
| Remote unlock: "did not accept the stored password" | The Windows password changed. Enter the new one at the computer: HKCUA, **Remote unlock**, **Turn on…** |
| Remote unlock: "from an older version of the agent" | At the computer, open HKCUA and press **Turn on…** next to **Remote unlock** |
| Remote unlock: "the sign-in screen does not answer" | The computer shows another person's sign-in, or Windows asks for Ctrl+Alt+Del first. Before version 0.14.1 also after Remote Desktop: update the agent, then turn remote unlock on again at the computer. After a restart use [sign-in from the hub](docs/COMPUTER-USE.md#sign-in-from-the-hub) |
| *Nobody is signed in*, and no button to sign in | Add accounts at the computer: HKCUA, **Accounts…**. Then turn on **Unlock and sign in from the hub** under **Permissions** |
| Sign-in: the computer is *Offline* after a restart | The service has no network before somebody signs in: Wi-Fi often connects only then. Or BitLocker asks for a PIN. Look in `services.msc` whether **HKCUA** is running, and whether your antivirus blocks `C:\Program Files\HKCUA\HKCUA.exe` |
| Sign-in: "the desktop is not locked" | Somebody else's desktop is open. Lock it first, in the menu of the computer |
| Sign-in: the password was not accepted | Enter the new one at the computer: HKCUA, **Accounts…**, **Add an account, or enter a new password…** |
| Chat: the key is refused | Copy it again under **AI models…**. An OpenAI key also needs credit at platform.openai.com, a ChatGPT subscription does not include that |
| Chat: "Talk" hears nothing | Windows: **Settings, Privacy & security, Microphone**, allow desktop apps. Then check which microphone is the default one |
| Chat: "Talk" does not understand your language | With ChatGPT's subscription or your own provider, Windows does the listening, in few languages. Save an OpenAI or Gemini key too, and it is used for listening |
| *Emergency stop* does not go away | On purpose: a person has to press **Resume** in the dashboard or **Continue** in the menu of the icon next to the clock |
| Apps wait again and again | Somebody uses the mouse or keyboard. Turn the waiting off under **Permissions**, *At the computer* |
| A program cannot be controlled | It runs as administrator, or it is on the list of blocked programs. The error in **Activity History** says which |

## Tailscale and Cloudflare Tunnel

| Sign | What to do |
|---|---|
| "The part of the hub that installs and controls programs is missing" | Install the `.deb` package of the same version once. On other Linux systems run `install.sh` again |
| There is no **Install** button | The hub installs these programs on Ubuntu only. The page and [docs/SECURE-ACCESS.md](docs/SECURE-ACCESS.md) say what to do elsewhere |
| The new address does not answer yet | It can need some minutes. Then look at the page's log |
| A change went back by itself | Risky changes need *Keep the change* within 60 seconds |

## The marketplace is empty

The first download of the official catalog takes some minutes. **Marketplace**, **Sources** shows the progress and the last error.
Without internet, the hub keeps the last copy.

## Go back

- A setting: **Settings**, **History**.
- A server: **Go back** on its page.
- Everything: `sudo hkmcp-hub restore <file>`. The replaced data is kept.
