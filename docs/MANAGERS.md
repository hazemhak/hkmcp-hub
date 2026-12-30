# SSH Manager and Windows Manager

Two services inside the hub. They look after your Linux servers and Windows computers, for you in the dashboard and for AI apps through
the same MCP address as everything else. Nothing is installed on the other machines, and no other program is needed on the hub's.

- [Add a Linux server, NAS or Raspberry Pi](SSH-MANAGER.md)
- [Add a Windows computer](WINDOWS-MANAGER.md)

Both are off until an administrator turns them on: **Native Services**, then **SSH Manager** or **Windows Manager**, then **Turn on**.
A manager that is off has no connections, no sessions and no tools.

## What an AI app may do

Every new machine starts with the **Monitoring** profile. You change it with **Permissions** on the machine's page.

| Profile | An app can |
|---|---|
| Monitoring | Look at status, processes, services, logs, updates. No commands, no files, no changes |
| Operator | Also work with files in the *allowed folders*, start and stop the *allowed services* and programs, and run the *prepared commands* you wrote |
| Administrator | Everything the account on the machine can do, including any command |
| Custom | Only what you tick |

The hub checks this on every call. It is a list of what is allowed, not a list of forbidden words in commands.

Where the limits come from, from the outside in ([full control](#full-control-of-one-ssh-server) replaces the second):

1. **Tools for AI apps** (Settings tab): a kind of operation that is off here is off for everyone.
2. **The machine's permissions**, or those of its group when it has none of its own.
3. **Apps and keys** (Settings tab): a limit for one app or one API key. It can only take away: fewer tools, fewer machines, a lower profile.
4. The normal rules of the hub: endpoints, users, read-only keys. See [Configuration](../CONFIGURATION.md#endpoints-users-and-keys).

A limit on an *app* goes by the name the app gives itself, so an app could avoid it by using another name. For a limit that holds,
give the app an API key of its own and limit the key.

## Approvals

These wait for your yes, unless you choose otherwise: any free command, deleting and overwriting files, installing and removing software,
updates, changes to services, ending processes, anything as root, restart and shutdown.

The request appears on the manager's **Overview**, and the menu shows how many wait. **View details** shows exactly what will run, where, and who asks.

- A yes counts once, for exactly this operation with these values on this machine. Any change needs a new request.
- Only an administrator who is signed in to the dashboard can decide. An app can never approve anything, its own requests least of all.
- The app waits 25 seconds for you. After that it is told to ask again when you have decided. The request itself stays valid for 15 minutes.

What you do yourself in the dashboard asks "are you sure?" instead.

### Full control of one SSH server

If you want no questions at all on a server, open it in the SSH Manager and turn on **Full control for AI apps**. It is off for every server
until you do, and it asks you to read and confirm a warning first. While it is on, apps may do everything on that server without approval:
any command, also as root, every file, services, software, restart and shutdown.

**This is a real risk.** Nobody checks a command before it runs. An app can make a mistake, and text in a file, log or web page can mislead it.
Use it only where you can lose everything and restore it, and keep a recent backup somewhere else.

- Only a signed-in administrator can turn it on. An app, an API key or the Operator role cannot.
- A red *Full control* badge shows it in the list and on the server's page. The history marks what ran without the usual approval.
- Turning it off works at once: one click, no question.
- These limits stay: kinds of operations you turned off for everyone, limits under **Apps and keys**, read-only keys, and the fingerprint check.
  To give full control to one app only, limit the others there.
- The file and process tools still refuse a few things that end badly, such as deleting `/etc` or the hub's own connection. A free command can do them.
- Copies of the server start without it, and it turns itself off when you change the server's address, port or account. A backup of the hub keeps it.
- For root, choose how: see [sudo](SSH-MANAGER.md#sudo).

## Compact Mode and Full Mode

In **Compact Mode** (the default) an app sees about nine tools per manager, such as `ssh_files` or `windows_services`, and chooses an *action*.
In **Full Mode** it sees one tool per operation, such as `ssh_read_file`. Permissions and approvals are the same.
Long tool lists cost an AI app attention, so stay with Compact Mode unless an app has trouble with it.
Change it under **Settings, Tools for AI apps**, or for one app under **Apps and keys**.

## Connect ChatGPT, Hermes and others

The tools appear at the hub's normal addresses. Nothing separate has to be connected.

**ChatGPT** needs a public https address ([how](../README.md#your-own-https-address)) and signs in with OAuth.
In ChatGPT's settings add a connector with the address `https://your-address/mcp`, sign in to the hub and approve.
**Hermes Agent** and most others use a key: create one under **API Keys**, then copy the finished configuration from **Groups and Endpoints, Connect a client**.

Apps that are connected already may need to read their tool list again after you turn a manager on. In ChatGPT that is *Refresh* on the connector.

Good first sentences: "List my servers and tell me if any disk is nearly full." "Which Windows services failed today?"

To give an app only these tools, make an endpoint with only *SSH Manager* or *Windows Manager* in it, and a key for that endpoint.

## Passwords and keys

- They are stored encrypted (XChaCha20-Poly1305). The master key is not in the database.
- Nobody can read them again: not the dashboard, not an app, not an export.
- **Settings, Credentials** lists what is stored and which machine uses it. Give one a new password or key there and every machine that uses it has it.
- **Duplicate without secrets** copies a machine without its password.

## History

**Command History** records who did what, where, how long it took and how it ended. File contents and command output are never stored, and
secrets are removed. What apps look at is recorded too; what you only look at in the dashboard is not.
Entries are kept for 90 days (Settings).

## Backup and restore

A normal backup of the hub (**Backup and Restore**) holds the machines, groups, permissions, confirmed fingerprints, prepared commands and the
encrypted credentials. Set a passphrase: without it the backup can only be opened on the same hub.
After restoring on another computer, everything connects as before. *This computer* in the Windows Manager then means the new one, if that runs Windows.

## Speed

One connection per machine stays open and is shared, and so does a PowerShell session on Windows. The first request pays for connecting; later ones do not.
Measured numbers: [Performance](PERFORMANCE.md#ssh-manager-and-windows-manager).

A command that may have run already is never sent again after a lost connection. The answer then says that the result is not known.
